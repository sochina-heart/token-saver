use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::compact::{Registry, ToolInput};
use crate::recall;
use crate::telemetry::{Entry, Logger, ReadRange, ToolResult};

use super::bash_read_range::parse_bash_read_range;
use super::cache_guard::CacheGuard;
use super::cache_usage::UsageTap;
use super::codex_auth::{is_codex_subscription_upstream, CodexAuthSource};
use super::dump::dump_artifact;
use super::envelope::{compact_mcp_shell_payload, split_codex_envelope};
use super::exec_js::{extract_exec_command, extract_mcp_command, is_mcp_remote_shell};
use super::json_rewrite::{rewrite_tool_outputs, OutputKind, OutputPatch};
use super::session::{request_cwd, turn_index};

pub(super) const MAX_REQUEST_BODY: usize = 32 * 1024 * 1024;
const MIN_SAVED_CHARS: usize = 16;
const BELOW_THRESHOLD_COMPACTOR: &str = "below_threshold";
const RECALL_FAILED_COMPACTOR: &str = "recall_failed";

pub const ANTHROPIC_API: &str = "https://api.anthropic.com";
pub const OPENAI_API: &str = "https://api.openai.com";
pub const CODEX_API: &str = "https://codex.openai.com";

pub struct Config {
    pub upstream: String,
    pub verbose: bool,
    pub logger: Arc<Logger>,
    pub registry: Arc<Registry>,
    pub dump_dir: String,
    pub codex_auth: bool,
}

pub struct Proxy {
    pub(crate) cfg: Config,
    client: reqwest::Client,
    pub(crate) codex_auth: Option<CodexAuthSource>,
    pub(super) cache_guard: Arc<Mutex<CacheGuard>>,
}

impl Proxy {
    pub fn new(cfg: Config) -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(300))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let codex_auth = if cfg.codex_auth {
            CodexAuthSource::new()
        } else {
            None
        };
        Self {
            cfg,
            client,
            codex_auth,
            cache_guard: Arc::new(Mutex::new(CacheGuard::default())),
        }
    }

    pub async fn handle_request(&self, req: Request) -> Response {
        let (parts, body) = req.into_parts();
        let method = parts.method.to_string();
        let path = parts.uri.path().to_string();
        if !is_safe_request_path(&path) {
            return error_response(StatusCode::BAD_REQUEST, "invalid request path");
        }
        let query = parts.uri.query().unwrap_or("").to_string();
        let headers = parts.headers;

        let upstream = self.resolve_upstream(&path, &headers);
        if upstream.is_empty() {
            return error_response(
                StatusCode::BAD_GATEWAY,
                "cannot detect upstream API; set --upstream or use proper auth headers",
            );
        }

        let body_bytes = match axum::body::to_bytes(body, MAX_REQUEST_BODY).await {
            Ok(b) => b,
            Err(_) => {
                return error_response(StatusCode::BAD_REQUEST, "failed to read request body")
            }
        };

        let content_type = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let content_encoding = headers
            .get("content-encoding")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let decoded_body = match decode_request_body(&body_bytes, content_encoding) {
            Ok(v) => v,
            Err(status) => {
                let msg = if status == StatusCode::PAYLOAD_TOO_LARGE {
                    "decompressed request body exceeds limit"
                } else {
                    "failed to decode request body"
                };
                return error_response(status, msg);
            }
        };
        let request_body = decoded_body.as_deref().unwrap_or(&body_bytes);
        let (new_body, entry) = self.process_request(request_body, &method, &path, content_type);

        let mut upstream_url = format!("{}{}", upstream, path);
        if !query.is_empty() {
            upstream_url.push('?');
            upstream_url.push_str(&query);
        }

        let req_method = match reqwest::Method::from_bytes(method.as_bytes()) {
            Ok(m) => m,
            Err(_) => {
                return error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "failed to create upstream request",
                )
            }
        };

        let mut up_headers = reqwest::header::HeaderMap::new();
        for key in headers.keys() {
            let lower = key.as_str().to_ascii_lowercase();
            if lower == "host"
                || lower == "connection"
                || lower == "transfer-encoding"
                || lower == "content-length"
                || (decoded_body.is_some() && lower == "content-encoding")
            {
                continue;
            }
            for v in headers.get_all(key) {
                if let (Ok(name), Ok(val)) = (
                    reqwest::header::HeaderName::from_bytes(key.as_str().as_bytes()),
                    reqwest::header::HeaderValue::from_bytes(v.as_bytes()),
                ) {
                    up_headers.append(name, val);
                }
            }
        }

        if is_codex_subscription_upstream(&upstream) {
            if let Some(src) = &self.codex_auth {
                if let Some(auth) = src.load() {
                    if let Ok(v) = reqwest::header::HeaderValue::from_str(&format!(
                        "Bearer {}",
                        auth.access_token
                    )) {
                        up_headers.insert(reqwest::header::AUTHORIZATION, v);
                    }
                    if !auth.account_id.is_empty() {
                        if let Ok(v) = reqwest::header::HeaderValue::from_str(&auth.account_id) {
                            up_headers.insert("chatgpt-account-id", v);
                        }
                    }
                }
            }
        }

        if self.cfg.verbose {
            eprintln!("→ {} {} ({} bytes)", method, upstream_url, new_body.len());
        }

        let resp = match self
            .client
            .request(req_method, &upstream_url)
            .headers(up_headers)
            .body(new_body)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return error_response(StatusCode::BAD_GATEWAY, &format!("upstream error: {}", e))
            }
        };

        let status_u16 = resp.status().as_u16();
        let mut resp_headers = HeaderMap::new();
        for (key, val) in resp.headers().iter() {
            let lower = key.as_str().to_ascii_lowercase();
            if lower == "transfer-encoding" || lower == "connection" || lower == "content-length" {
                continue;
            }
            if let (Ok(name), Ok(value)) = (
                axum::http::HeaderName::from_bytes(key.as_str().as_bytes()),
                axum::http::HeaderValue::from_bytes(val.as_bytes()),
            ) {
                resp_headers.insert(name, value);
            }
        }

        let is_sse = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_ascii_lowercase().contains("text/event-stream"))
            .unwrap_or(false);
        let logger = entry
            .as_ref()
            .filter(|e| !e.tool_results.is_empty() || e.cache_bypassed)
            .map(|_| self.cfg.logger.clone());
        let stream = resp.bytes_stream();
        let guard = self.cache_guard.clone();
        let tapped = futures_util::stream::unfold(
            (stream, UsageTap::new(is_sse), entry, logger, guard),
            |(mut stream, mut tap, mut entry, logger, guard)| async move {
                match stream.next().await {
                    Some(item) => {
                        if let Ok(chunk) = &item {
                            tap.feed(chunk);
                        }
                        Some((item, (stream, tap, entry, logger, guard)))
                    }
                    None => {
                        tap.finish();
                        if let Some(e) = entry.as_mut() {
                            e.prompt_tokens = tap.usage.prompt_tokens;
                            e.cached_tokens = tap.usage.cached_tokens;
                            e.cache_hit_pct = tap.usage.hit_pct();
                            let compacted = e
                                .tool_results
                                .iter()
                                .any(|tr| tr.compacted_chars < tr.original_chars);
                            guard.lock().unwrap_or_else(|p| p.into_inner()).observe(
                                &e.session_key,
                                tap.usage,
                                compacted,
                                now_unix(),
                            );
                            if let Some(logger) = logger.as_ref() {
                                logger.log(e);
                            }
                        }
                        None
                    }
                }
            },
        );
        let body = Body::from_stream(tapped);
        let mut response = Response::new(body);
        *response.status_mut() =
            StatusCode::from_u16(status_u16).unwrap_or(StatusCode::BAD_GATEWAY);
        *response.headers_mut() = resp_headers;

        if self.cfg.verbose {
            eprintln!("← {}", status_u16);
        }

        response
    }

    pub(crate) fn resolve_upstream(&self, path: &str, headers: &HeaderMap) -> String {
        if !self.cfg.upstream.is_empty() {
            return self.cfg.upstream.trim_end_matches('/').to_string();
        }

        if path.starts_with("/v1/messages") || path.starts_with("/v1/complete") {
            return ANTHROPIC_API.to_string();
        }
        if path.starts_with("/v1/responses")
            || path.starts_with("/v1/chat/completions")
            || path.starts_with("/v1/completions")
            || path.starts_with("/v1/embeddings")
        {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if auth.starts_with("Bearer sk-") || auth.starts_with("Bearer sess-") {
                return OPENAI_API.to_string();
            }
            if let Some(src) = &self.codex_auth {
                if let Some(a) = src.load() {
                    if !a.access_token.is_empty() {
                        return CODEX_API.to_string();
                    }
                }
            }
            return OPENAI_API.to_string();
        }

        if headers
            .get("x-api-key")
            .and_then(|v| v.to_str().ok())
            .map(|v| !v.is_empty())
            .unwrap_or(false)
        {
            return ANTHROPIC_API.to_string();
        }
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if auth.starts_with("Bearer ") {
            return OPENAI_API.to_string();
        }
        String::new()
    }

    pub(crate) fn process_request(
        &self,
        body: &[u8],
        method: &str,
        path: &str,
        content_type: &str,
    ) -> (Vec<u8>, Option<Entry>) {
        let supports_tool_outputs = path.starts_with("/v1/messages")
            || path.starts_with("/v1/chat/completions")
            || path.starts_with("/v1/responses");
        if method != "POST" || !content_type.contains("json") || !supports_tool_outputs {
            return (body.to_vec(), None);
        }
        let mut req: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(_) => return (body.to_vec(), None),
        };

        let mut entry = Entry {
            timestamp: now_unix(),
            path: path.to_string(),
            turn_index: turn_index(&req),
            level: self.cfg.registry.level().get(),
            cwd: request_cwd(&req),
            ..Default::default()
        };
        entry.session_key = cache_session_key(&req, &entry.cwd);
        let bypassed = self
            .cache_guard
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_bypassed(&entry.session_key, entry.timestamp);
        if bypassed {
            entry.cache_bypassed = true;
            entry.history_frozen = true;
            return (body.to_vec(), Some(entry));
        }

        let has_messages = req
            .get("messages")
            .and_then(Value::as_array)
            .map(|a| !a.is_empty())
            .unwrap_or(false);
        let has_input = req
            .get("input")
            .and_then(Value::as_array)
            .map(|a| !a.is_empty())
            .unwrap_or(false);

        let mut patches = Vec::new();
        let modified = if has_messages {
            let messages = req
                .get_mut("messages")
                .and_then(Value::as_array_mut)
                .unwrap();
            let tool_use_map = build_tool_use_map(messages);
            self.process_messages_request(messages, &tool_use_map, &mut entry, &mut patches)
        } else if has_input {
            let input = req.get_mut("input").and_then(Value::as_array_mut).unwrap();
            let tool_use_map = build_responses_tool_use_map(input);
            self.process_responses_request(input, &tool_use_map, &mut entry, &mut patches)
        } else {
            return (body.to_vec(), None);
        };

        for tr in &entry.tool_results {
            entry.total_original += tr.original_chars;
            entry.total_compacted += tr.compacted_chars;
        }
        if entry.total_original > 0 {
            entry.total_saving_pct =
                100 - (entry.total_compacted as i64 * 100 / entry.total_original as i64);
        }
        entry.history_frozen = true;
        entry.below_threshold = entry
            .tool_results
            .iter()
            .any(|tr| tr.compactor == BELOW_THRESHOLD_COMPACTOR);

        if !modified {
            return (body.to_vec(), Some(entry));
        }

        match rewrite_tool_outputs(body, &patches) {
            Some(rewritten) => {
                entry.rewritten = true;
                entry.rewrite_saved_chars = body.len().saturating_sub(rewritten.len());
                (rewritten, Some(entry))
            }
            None => {
                entry.rewrite_failed = true;
                (body.to_vec(), Some(entry))
            }
        }
    }

    fn process_messages_request(
        &self,
        messages: &mut [Value],
        tool_use_map: &HashMap<String, ToolUse>,
        entry: &mut Entry,
        patches: &mut Vec<OutputPatch>,
    ) -> bool {
        if tool_use_map.is_empty() {
            return false;
        }
        // Freeze historical tool results so prompt-cache prefixes stay byte-stable.
        let new_turn_idx = match index_of_new_turn_user_message(messages) {
            Some(idx) => idx,
            None => return false,
        };
        let m = match messages[new_turn_idx].as_object_mut() {
            Some(m) => m,
            None => return false,
        };
        let content = match m.get_mut("content").and_then(Value::as_array_mut) {
            Some(c) => c,
            None => return false,
        };
        let mut modified = false;

        for block in content.iter_mut() {
            let b = match block.as_object_mut() {
                Some(b) => b,
                None => continue,
            };
            if b.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let tool_use_id = b
                .get("tool_use_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
            if is_error {
                continue;
            }
            let tu = match tool_use_map.get(&tool_use_id) {
                Some(tu) => tu,
                None => continue,
            };
            let raw = extract_text_content(b);
            if raw.is_empty() {
                continue;
            }
            let result = self.cfg.registry.compact(&tu.name, &tu.input, &raw);
            let worth = result.changed && savings_reach_threshold(raw.len(), result.output.len());
            let mut final_out = raw.clone();
            let mut compactor = if result.changed {
                BELOW_THRESHOLD_COMPACTOR
            } else {
                result.compactor_name.as_str()
            };
            let mut recall_id = String::new();
            let mut recall_error = String::new();
            if worth {
                match archive_compaction(&raw, result.output.clone()) {
                    Ok((archived_out, id)) => {
                        final_out = archived_out;
                        recall_id = id;
                        set_text_content(b, &final_out);
                        patches.push(OutputPatch {
                            id: tool_use_id.clone(),
                            kind: OutputKind::Anthropic,
                            new_text: final_out.clone(),
                        });
                        modified = true;
                        compactor = result.compactor_name.as_str();
                    }
                    Err(e) => {
                        compactor = RECALL_FAILED_COMPACTOR;
                        recall_error = e;
                    }
                }
            }
            let mut tr = telemetry_for_final(
                &tool_use_id,
                tu,
                &raw,
                &final_out,
                compactor,
                &recall_id,
                &recall_error,
            );
            if compactor == "passthrough" {
                tr.passthrough_reason = result.passthrough_reason.clone();
            }
            entry.tool_results.push(tr);
            dump_artifact(self, &tool_use_id, tu, &raw, &final_out, compactor);
        }
        modified
    }

    fn process_responses_request(
        &self,
        input: &mut [Value],
        tool_use_map: &HashMap<String, ToolUse>,
        entry: &mut Entry,
        patches: &mut Vec<OutputPatch>,
    ) -> bool {
        if tool_use_map.is_empty() {
            return false;
        }
        // Only trailing tool outputs of the current turn are compacted. Older
        // outputs are sent with their previously recorded bytes unchanged.
        let trailing_output = input
            .last()
            .and_then(Value::as_object)
            .and_then(|b| b.get("type"))
            .and_then(Value::as_str)
            .map(|t| t == "function_call_output" || t == "custom_tool_call_output")
            .unwrap_or(false);
        if !trailing_output {
            return false;
        }
        let last_call_idx = last_responses_tool_call_index(input);
        let mut modified = false;

        for (item_idx, item) in input.iter_mut().enumerate() {
            if item_idx as isize <= last_call_idx {
                continue;
            }
            let block = match item.as_object_mut() {
                Some(b) => b,
                None => continue,
            };
            let typ = block.get("type").and_then(Value::as_str).unwrap_or("");
            if typ != "function_call_output" && typ != "custom_tool_call_output" {
                continue;
            }
            let call_id = block
                .get("call_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if call_id.is_empty() {
                continue;
            }
            let tu = match tool_use_map.get(&call_id) {
                Some(tu) => tu,
                None => continue,
            };
            let raw = extract_responses_output_text(block);
            if raw.is_empty() {
                continue;
            }
            let (header, body, had_envelope) = split_codex_envelope(&raw);
            let result = compact_tool_output(self, tu, &body);
            let candidate = if result.changed {
                if had_envelope {
                    format!("{}{}", header, result.output)
                } else {
                    result.output.clone()
                }
            } else {
                raw.clone()
            };
            let worth = result.changed && savings_reach_threshold(raw.len(), candidate.len());
            let mut final_out = raw.clone();
            let mut compactor = if result.changed {
                BELOW_THRESHOLD_COMPACTOR
            } else {
                result.compactor_name.as_str()
            };
            let mut recall_id = String::new();
            let mut recall_error = String::new();
            if worth {
                match archive_compaction(&raw, candidate) {
                    Ok((archived_out, id)) => {
                        final_out = archived_out;
                        recall_id = id;
                        set_responses_output_text(block, &final_out);
                        patches.push(OutputPatch {
                            id: call_id.clone(),
                            kind: OutputKind::Responses,
                            new_text: final_out.clone(),
                        });
                        modified = true;
                        compactor = result.compactor_name.as_str();
                    }
                    Err(e) => {
                        compactor = RECALL_FAILED_COMPACTOR;
                        recall_error = e;
                    }
                }
            }
            let mut tr = telemetry_for_final(
                &call_id,
                tu,
                &raw,
                &final_out,
                compactor,
                &recall_id,
                &recall_error,
            );
            if compactor == "passthrough" {
                tr.passthrough_reason = result.passthrough_reason.clone();
            }
            entry.tool_results.push(tr);
            dump_artifact(self, &call_id, tu, &raw, &final_out, compactor);
        }
        modified
    }
}

pub(super) fn savings_reach_threshold(raw_len: usize, new_len: usize) -> bool {
    raw_len.saturating_sub(new_len) >= MIN_SAVED_CHARS
}

fn has_digit_marker(line: &str, needle: &str, suffix: &str) -> bool {
    let mut rest = line;
    while let Some(pos) = rest.find(needle) {
        let after = &rest[pos + needle.len()..];
        let digits = after.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0 {
            let tail = &after[digits..];
            if let Some(rest) = tail.strip_prefix(suffix) {
                let boundary = rest
                    .chars()
                    .next()
                    .map(|c| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(true);
                if boundary {
                    return true;
                }
            }
        }
        rest = after;
    }
    false
}

pub(super) fn has_omission_marker(text: &str) -> bool {
    text.lines().any(|line| {
        has_digit_marker(line, "... omitted ", " lines")
            || has_digit_marker(line, "... omitted ", " chars")
            || has_digit_marker(line, "... +", " more")
    })
}

/// Archive the original output for every accepted rewrite. When the compacted
/// output visibly dropped lines and the hint still leaves the rewrite above
/// the savings threshold, append a short recall suffix pointing at the archive.
/// Returns the final compacted text and the recall id. On archive failure the
/// caller must fall back to the raw output and record the returned error.
pub(super) fn archive_compaction(raw: &str, compacted: String) -> Result<(String, String), String> {
    let id = match recall::store(raw) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("warning: cannot store recall output: {}", e);
            return Err(e);
        }
    };
    if !has_omission_marker(&compacted) || compacted_json_body(&compacted) {
        return Ok((compacted, id));
    }
    let hint = format!("\n[token-saver recall: tks recall {}]", id);
    if savings_reach_threshold(raw.len(), compacted.len() + hint.len()) {
        Ok((format!("{}{}", compacted, hint), id))
    } else {
        Ok((compacted, id))
    }
}

pub(super) fn cache_session_key(req: &Value, cwd: &str) -> String {
    let explicit = req
        .get("prompt_cache_key")
        .and_then(Value::as_str)
        .or_else(|| req.get("session_id").and_then(Value::as_str))
        .or_else(|| req.get("conversation_id").and_then(Value::as_str));
    if let Some(key) = explicit.map(str::trim).filter(|k| !k.is_empty()) {
        return format!("key:{}", key);
    }
    let cwd = cwd.trim();
    let seed = conversation_seed(req);
    if !seed.is_empty() {
        let fp = recall::content_id(&seed);
        if cwd.is_empty() {
            return format!("conv:{fp}");
        }
        return format!("cwd:{cwd}#{fp}");
    }
    if cwd.is_empty() {
        "default".to_string()
    } else {
        format!("cwd:{}", cwd)
    }
}

fn compacted_json_body(text: &str) -> bool {
    let (_, body, _) = split_codex_envelope(text);
    let trimmed = body.trim();
    (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<Value>(trimmed).is_ok()
}

fn conversation_seed(req: &Value) -> String {
    if let Some(messages) = req.get("messages").and_then(Value::as_array) {
        for message in messages {
            if message.get("role").and_then(Value::as_str) == Some("user") {
                let text = message_text(message.get("content"));
                if !text.is_empty() {
                    return text;
                }
            }
        }
    }
    if let Some(input) = req.get("input").and_then(Value::as_array) {
        for item in input {
            if item.get("role").and_then(Value::as_str) == Some("user") {
                let text = message_text(item.get("content"));
                if !text.is_empty() {
                    return text;
                }
            }
        }
    }
    String::new()
}

fn message_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| part.as_str())
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

pub(super) fn decode_request_body(
    body: &[u8],
    content_encoding: &str,
) -> Result<Option<Vec<u8>>, StatusCode> {
    match content_encoding.trim().to_ascii_lowercase().as_str() {
        "zstd" => {
            let decoder = match zstd::stream::read::Decoder::new(body) {
                Ok(d) => d,
                Err(_) => return Ok(None),
            };
            let mut out = Vec::new();
            if decoder
                .take(MAX_REQUEST_BODY as u64 + 1)
                .read_to_end(&mut out)
                .is_err()
            {
                return Ok(None);
            }
            if out.len() > MAX_REQUEST_BODY {
                return Err(StatusCode::PAYLOAD_TOO_LARGE);
            }
            Ok(Some(out))
        }
        _ => Ok(None),
    }
}

pub(super) fn is_safe_request_path(path: &str) -> bool {
    if !path.starts_with('/') || path.bytes().any(|b| b == b'\\' || b < 0x20 || b == 0x7f) {
        return false;
    }
    if path.split('/').any(|seg| seg == "." || seg == "..") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    !(lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c"))
}

fn error_response(status: StatusCode, msg: &str) -> Response {
    (
        status,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; charset=utf-8",
        )],
        format!("{}\n", msg),
    )
        .into_response()
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn index_of_new_turn_user_message(messages: &[Value]) -> Option<usize> {
    if messages.is_empty() {
        return None;
    }
    let last = messages.len() - 1;
    let m = messages[last].as_object()?;
    if m.get("role").and_then(Value::as_str) != Some("user") {
        return None;
    }
    let content = m.get("content").and_then(Value::as_array)?;
    for block in content {
        if let Some(b) = block.as_object() {
            if b.get("type").and_then(Value::as_str) == Some("tool_result") {
                return Some(last);
            }
        }
    }
    None
}

pub fn last_responses_tool_call_index(input: &[Value]) -> isize {
    let mut last: isize = -1;
    for (i, item) in input.iter().enumerate() {
        if let Some(b) = item.as_object() {
            let typ = b.get("type").and_then(Value::as_str).unwrap_or("");
            if typ == "function_call" || typ == "custom_tool_call" {
                last = i as isize;
            }
        }
    }
    last
}

#[derive(Debug, Clone, Default)]
pub struct ToolUse {
    pub name: String,
    pub input: ToolInput,
}

const SUMMARY_MAX_LEN: usize = 4096;

pub fn tool_use_summary(tu: &ToolUse) -> String {
    match tu.name.as_str() {
        "Bash" => {
            let cmd = tu
                .input
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("");
            if cmd.len() > SUMMARY_MAX_LEN {
                let mut end = SUMMARY_MAX_LEN;
                while !cmd.is_char_boundary(end) {
                    end -= 1;
                }
                return format!("{}...(truncated)", &cmd[..end]);
            }
            cmd.to_string()
        }
        "Read" => {
            let path = tu
                .input
                .get("file_path")
                .and_then(Value::as_str)
                .unwrap_or("");
            let (off, has_off) = read_int_input(&tu.input, "offset");
            let (lim, has_lim) = read_int_input(&tu.input, "limit");
            if has_off || has_lim {
                format!("{} offset={} limit={}", path, off, lim)
            } else {
                path.to_string()
            }
        }
        "Glob" => {
            let pattern = tu
                .input
                .get("pattern")
                .and_then(Value::as_str)
                .unwrap_or("");
            let path = tu.input.get("path").and_then(Value::as_str).unwrap_or("");
            if !path.is_empty() {
                format!("{} in {}", pattern, path)
            } else {
                pattern.to_string()
            }
        }
        "Edit" | "Write" | "MultiEdit" => tu
            .input
            .get("file_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        "Grep" => {
            let pattern = tu
                .input
                .get("pattern")
                .and_then(Value::as_str)
                .unwrap_or("");
            let path = tu.input.get("path").and_then(Value::as_str).unwrap_or("");
            format!("{} in {}", pattern, path)
        }
        _ => tu.name.clone(),
    }
}

pub fn read_int_input(in_map: &ToolInput, key: &str) -> (i64, bool) {
    match in_map.get(key) {
        None => (0, false),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                (i, true)
            } else if let Some(f) = n.as_f64() {
                (f as i64, true)
            } else {
                (0, false)
            }
        }
        Some(Value::String(s)) => {
            if s.is_empty() {
                return (0, false);
            }
            if s.bytes().all(|b| b.is_ascii_digit()) {
                match s.parse::<i64>() {
                    Ok(n) => (n, true),
                    Err(_) => (0, false),
                }
            } else {
                (0, false)
            }
        }
        _ => (0, false),
    }
}

pub(super) fn int_from_input(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i
            } else if let Some(f) = n.as_f64() {
                f as i64
            } else {
                0
            }
        }
        _ => 0,
    }
}

pub(super) fn build_tool_use_map(messages: &[Value]) -> HashMap<String, ToolUse> {
    let mut m = HashMap::new();
    for msg in messages {
        let msg_map = match msg.as_object() {
            Some(o) => o,
            None => continue,
        };
        if msg_map.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let content = match msg_map.get("content").and_then(Value::as_array) {
            Some(c) => c,
            None => continue,
        };
        for block in content {
            let b = match block.as_object() {
                Some(b) => b,
                None => continue,
            };
            if b.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let id = b.get("id").and_then(Value::as_str).unwrap_or("");
            let name = b.get("name").and_then(Value::as_str).unwrap_or("");
            let input = b
                .get("input")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if !id.is_empty() && !name.is_empty() {
                m.insert(
                    id.to_string(),
                    ToolUse {
                        name: name.to_string(),
                        input,
                    },
                );
            }
        }
    }
    m
}

pub(super) fn build_responses_tool_use_map(input: &[Value]) -> HashMap<String, ToolUse> {
    let mut m = HashMap::new();
    for item in input {
        let block = match item.as_object() {
            Some(b) => b,
            None => continue,
        };
        let typ = block.get("type").and_then(Value::as_str).unwrap_or("");
        let call_id = block.get("call_id").and_then(Value::as_str).unwrap_or("");
        if call_id.is_empty() {
            continue;
        }
        match typ {
            "function_call" => {
                let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                let arguments = block.get("arguments").and_then(Value::as_str).unwrap_or("");
                m.insert(
                    call_id.to_string(),
                    normalize_responses_tool_use(name, arguments, ""),
                );
            }
            "custom_tool_call" => {
                let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                let input_text = block.get("input").and_then(Value::as_str).unwrap_or("");
                m.insert(
                    call_id.to_string(),
                    normalize_responses_tool_use(name, "", input_text),
                );
            }
            _ => {}
        }
    }
    m
}

fn compact_tool_output(proxy: &Proxy, tu: &ToolUse, body: &str) -> crate::compact::CompactResult {
    if tu.input.get("mcp_shell").and_then(Value::as_bool) == Some(true) {
        let mut inner_name = "passthrough".to_string();
        let mut inner_reason = String::new();
        let compacted = compact_mcp_shell_payload(body, |inner| {
            let result = proxy.cfg.registry.compact(&tu.name, &tu.input, inner);
            inner_name = result.compactor_name;
            inner_reason = result.passthrough_reason;
            result.output
        });
        let changed = compacted != body;
        return crate::compact::CompactResult {
            output: compacted,
            compactor_name: if changed {
                inner_name
            } else {
                "passthrough".to_string()
            },
            changed,
            passthrough_reason: if changed {
                String::new()
            } else if inner_reason.is_empty() {
                "non_bash".to_string()
            } else {
                inner_reason
            },
        };
    }
    proxy.cfg.registry.compact(&tu.name, &tu.input, body)
}

fn bash_tool_use(cmd: String, mcp_shell: bool) -> ToolUse {
    let mut input = ToolInput::new();
    input.insert("command".to_string(), Value::String(cmd));
    if mcp_shell {
        input.insert("mcp_shell".to_string(), Value::Bool(true));
    }
    ToolUse {
        name: "Bash".to_string(),
        input,
    }
}

pub(super) fn normalize_responses_tool_use(
    name: &str,
    arguments: &str,
    input_text: &str,
) -> ToolUse {
    match name {
        "exec_command" => {
            let mut cmd = extract_json_string_field(arguments, "cmd");
            if cmd.is_empty() {
                cmd = extract_json_string_field(arguments, "command");
            }
            if cmd.is_empty() {
                cmd = input_text.to_string();
            }
            bash_tool_use(cmd, false)
        }
        "exec" => {
            if let Some(extracted) = extract_exec_command(input_text) {
                return bash_tool_use(extracted.command, extracted.mcp_shell);
            }
            let mut input = ToolInput::new();
            if !input_text.is_empty() {
                input.insert("input".to_string(), Value::String(input_text.to_string()));
            }
            ToolUse {
                name: name.to_string(),
                input,
            }
        }
        "read_file" | "read" => {
            let path = extract_json_string_field(arguments, "file_path");
            let mut input = ToolInput::new();
            input.insert("file_path".to_string(), Value::String(path));
            ToolUse {
                name: "Read".to_string(),
                input,
            }
        }
        "grep" => {
            let mut input = ToolInput::new();
            input.insert(
                "pattern".to_string(),
                Value::String(extract_json_string_field(arguments, "pattern")),
            );
            input.insert(
                "path".to_string(),
                Value::String(extract_json_string_field(arguments, "path")),
            );
            ToolUse {
                name: "Grep".to_string(),
                input,
            }
        }
        other if is_mcp_remote_shell(other) => {
            if let Some(cmd) = extract_mcp_command(arguments, input_text) {
                return bash_tool_use(cmd, true);
            }
            let mut input = ToolInput::new();
            if !input_text.is_empty() {
                input.insert("input".to_string(), Value::String(input_text.to_string()));
            }
            ToolUse {
                name: name.to_string(),
                input,
            }
        }
        _ => {
            let mut input = ToolInput::new();
            if !input_text.is_empty() {
                input.insert("input".to_string(), Value::String(input_text.to_string()));
            }
            ToolUse {
                name: name.to_string(),
                input,
            }
        }
    }
}

pub(super) fn extract_json_string_field(raw: &str, key: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let payload: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => return String::new(),
    };
    payload
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub(super) fn telemetry_for_final(
    id: &str,
    tu: &ToolUse,
    raw: &str,
    final_out: &str,
    compactor_name: &str,
    recall_id: &str,
    recall_error: &str,
) -> ToolResult {
    let (path, rng) = tool_read_target(tu);
    let original = raw.len();
    let compacted = final_out.len();
    let saving_pct = if original > 0 {
        100 - (compacted as i64 * 100 / original as i64)
    } else {
        0
    };
    ToolResult {
        tool_use_id: id.to_string(),
        tool_name: tu.name.clone(),
        input_summary: tool_use_summary(tu),
        original_chars: original,
        compacted_chars: compacted,
        saving_pct,
        compactor: compactor_name.to_string(),
        file_path: path,
        read_range: rng,
        recall_id: recall_id.to_string(),
        recall_error: recall_error.to_string(),
        passthrough_reason: String::new(),
    }
}

pub fn tool_read_target(tu: &ToolUse) -> (String, Option<ReadRange>) {
    match tu.name.as_str() {
        "Read" => {
            let path = tu
                .input
                .get("file_path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if path.is_empty() {
                return (String::new(), None);
            }
            let offset = int_from_input(tu.input.get("offset"));
            let limit = int_from_input(tu.input.get("limit"));
            if offset == 0 && limit == 0 {
                return (path, None);
            }
            let from = if offset <= 0 { 1 } else { offset };
            let to = if limit > 0 { from + limit - 1 } else { 0 };
            (path, Some(ReadRange { from, to }))
        }
        "Edit" | "Write" | "MultiEdit" => {
            let path = tu
                .input
                .get("file_path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            (path, None)
        }
        "Bash" => {
            let cmd = tu
                .input
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("");
            if cmd.is_empty() {
                return (String::new(), None);
            }
            let br = match parse_bash_read_range(cmd) {
                Some(br) => br,
                None => return (String::new(), None),
            };
            if !br.path.starts_with('/') {
                return (String::new(), None);
            }
            if br.range_from == 0 && br.range_to == 0 {
                return (br.path, None);
            }
            (
                br.path,
                Some(ReadRange {
                    from: br.range_from,
                    to: br.range_to,
                }),
            )
        }
        _ => (String::new(), None),
    }
}

pub(super) fn extract_text_content(block: &Map<String, Value>) -> String {
    match block.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => {
            let mut parts: Vec<String> = Vec::new();
            for item in arr {
                if let Some(m) = item.as_object() {
                    if m.get("type").and_then(Value::as_str) == Some("text") {
                        if let Some(t) = m.get("text").and_then(Value::as_str) {
                            parts.push(t.to_string());
                        }
                    }
                }
            }
            parts.join("\n")
        }
        _ => String::new(),
    }
}

pub(super) fn set_text_content(block: &mut Map<String, Value>, new_text: &str) {
    match block.get("content") {
        Some(Value::String(_)) => {
            block.insert("content".to_string(), Value::String(new_text.to_string()));
        }
        Some(Value::Array(_)) => {
            block.insert(
                "content".to_string(),
                json!([{"type": "text", "text": new_text}]),
            );
        }
        _ => {}
    }
}

pub(super) fn extract_responses_output_text(block: &Map<String, Value>) -> String {
    match block.get("output") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => {
            let mut parts: Vec<String> = Vec::new();
            for item in arr {
                if let Some(m) = item.as_object() {
                    if m.get("type").and_then(Value::as_str) == Some("input_text") {
                        if let Some(text) = m.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                parts.push(text.to_string());
                            }
                        }
                    }
                }
            }
            parts.join("\n")
        }
        _ => String::new(),
    }
}

pub(super) fn set_responses_output_text(block: &mut Map<String, Value>, new_text: &str) {
    match block.get("output") {
        Some(Value::String(_)) => {
            block.insert("output".to_string(), Value::String(new_text.to_string()));
        }
        Some(Value::Array(_)) => {
            block.insert(
                "output".to_string(),
                json!([{"type": "input_text", "text": new_text}]),
            );
        }
        _ => {}
    }
}
