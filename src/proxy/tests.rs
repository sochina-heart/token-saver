use super::json_rewrite::{rewrite_tool_outputs, OutputKind, OutputPatch};
use super::proxy::*;
use super::{
    is_codex_subscription_upstream, split_codex_envelope, turn_index, BashReadRange,
    CodexAuthSource,
};
use axum::body::Body;
use axum::extract::{Request as AxumRequest, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Router;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::compact::Registry;
use crate::telemetry::Logger;

fn new_test_proxy_with_logger(upstream: &str) -> (Proxy, Arc<Logger>) {
    let logger = Arc::new(Logger::in_memory());
    let mut p = Proxy::new(Config {
        upstream: upstream.to_string(),
        verbose: false,
        logger: logger.clone(),
        registry: Arc::new(Registry::default_registry()),
        dump_dir: String::new(),
        codex_auth: false,
    });
    p.codex_auth = None;
    (p, logger)
}

fn new_test_proxy(upstream: &str) -> Proxy {
    new_test_proxy_with_logger(upstream).0
}

fn new_test_proxy_at_level(upstream: &str, level: i64) -> Proxy {
    let mut p = Proxy::new(Config {
        upstream: upstream.to_string(),
        verbose: false,
        logger: Arc::new(Logger::in_memory()),
        registry: Arc::new(
            Registry::default_registry()
                .with_level(crate::compact::CompressionLevel::parse_i64(level).unwrap()),
        ),
        dump_dir: String::new(),
        codex_auth: false,
    });
    p.codex_auth = None;
    p
}

fn compact_expected(p: &Proxy, tool_name: &str, input: Value, raw: &str) -> String {
    let map = input.as_object().unwrap().clone();
    p.cfg.registry.compact(tool_name, &map, raw).output
}

fn messy_passthrough_output() -> String {
    let mut raw = String::new();
    for i in 0..120 {
        raw.push_str("\x1b[31mdup line\x1b[0m\n");
        raw.push_str("dup line\ndup line\n");
        if i == 60 {
            raw.push_str("ERROR: middle failure\n");
        }
        raw.push_str(&format!("INFO repeated log line {}\n", i));
    }
    raw
}

fn headers_with(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.insert(
            HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    h
}

struct TempDir {
    path: std::path::PathBuf,
}

impl std::ops::Deref for TempDir {
    type Target = std::path::Path;

    fn deref(&self) -> &std::path::Path {
        &self.path
    }
}

impl AsRef<std::path::Path> for TempDir {
    fn as_ref(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn temp_dir() -> TempDir {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("token-saver-test-{}-{}", std::process::id(), n));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    TempDir { path: dir }
}

#[test]
fn split_codex_envelope_cases() {
    let raw = "Chunk ID: abc123\nWall time: 0.05 seconds\nProcess exited with code 0\nOriginal token count: 80\nOutput:\nOn branch main\n";
    let (header, body, ok) = split_codex_envelope(raw);
    assert!(ok);
    assert_eq!(body, "On branch main\n");
    assert_eq!(format!("{}{}", header, body), raw);

    let raw = "On branch main\nmodified: foo.go\n";
    let (header, body, ok) = split_codex_envelope(raw);
    assert!(!ok);
    assert_eq!(header, "");
    assert_eq!(body, raw);

    let raw = "Chunk ID: def456\nWall time: 0.10 seconds\nProcess exited with code 0\nOriginal token count: 14810\nOutput:\nTotal output lines: 1993\n\ndiff --git a/foo b/foo\n";
    let (header, body, ok) = split_codex_envelope(raw);
    assert!(ok);
    assert_eq!(body, "diff --git a/foo b/foo\n");
    assert!(header.contains("Total output lines: 1993"));
    assert_eq!(format!("{}{}", header, body), raw);

    let raw = "Chunk ID: 0\nWall time: 0.05 seconds\nProcess exited with code 0\nOriginal token count: 0\nOutput:\n";
    let (header, body, ok) = split_codex_envelope(raw);
    assert!(ok);
    assert_eq!(body, "");
    assert_eq!(header, raw);

    let raw = "Some other format\nOutput:\nhello\n";
    let (_, body, ok) = split_codex_envelope(raw);
    assert!(!ok);
    assert_eq!(body, raw);
}

#[test]
fn turn_index_cases() {
    let req = json!({"messages": [
        {"role": "user", "content": "hi"},
        {"role": "assistant", "content": "hello"},
        {"role": "user", "content": "next"},
        {"role": "assistant", "content": "ok"},
        {"role": "user", "content": "more"}
    ]});
    assert_eq!(turn_index(&req), 2);

    let req = json!({"input": [
        {"type": "message", "role": "user"},
        {"type": "function_call", "call_id": "c1"},
        {"type": "function_call_output", "call_id": "c1"},
        {"type": "function_call", "call_id": "c2"}
    ]});
    assert_eq!(turn_index(&req), 2);
    assert_eq!(turn_index(&json!({})), 0);
    assert_eq!(turn_index(&json!({"system": "anything"})), 0);
}

#[test]
fn bash_read_range_cases() {
    struct Case {
        name: &'static str,
        cmd: &'static str,
        ok: bool,
        path: &'static str,
        from: i64,
        to: i64,
    }
    let cases = [
        Case {
            name: "cat",
            cmd: "cat /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "less",
            cmd: "less /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "more",
            cmd: "more /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "nl bare",
            cmd: "nl /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "nl flag",
            cmd: "nl -ba /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "sed",
            cmd: "sed -n '10,30p' /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 10,
            to: 30,
        },
        Case {
            name: "head",
            cmd: "head -n 50 /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 1,
            to: 50,
        },
        Case {
            name: "tail",
            cmd: "tail -n 50 /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: -50,
            to: -1,
        },
        Case {
            name: "nl|sed",
            cmd: "nl -ba /a/b/c.go | sed -n '10,30p'",
            ok: true,
            path: "/a/b/c.go",
            from: 10,
            to: 30,
        },
        Case {
            name: "cd cat",
            cmd: "cd /tmp && cat /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "cd sed",
            cmd: "cd /tmp && sed -n '1,5p' /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 1,
            to: 5,
        },
        Case {
            name: "env",
            cmd: "LC_ALL=C cat /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "env cd",
            cmd: "LC_ALL=C cd /tmp && cat /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "grep",
            cmd: "grep -r foo /a",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "find",
            cmd: "find /a -name foo",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "ls",
            cmd: "ls /a",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "wc",
            cmd: "wc -l /a/b/c.go",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "dev",
            cmd: "cat /dev/null",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "flag path",
            cmd: "cat -n",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
    ];
    for c in cases {
        let got = BashReadRange::default();
        let res = super::parse_bash_read_range(c.cmd);
        match (res, c.ok) {
            (Some(r), true) => {
                assert_eq!(r.path, c.path, "{}", c.name);
                assert_eq!(r.range_from, c.from, "{}", c.name);
                assert_eq!(r.range_to, c.to, "{}", c.name);
            }
            (None, false) => {}
            (r, _) => panic!(
                "{}: unexpected result {:?} want ok={}",
                c.name,
                r.unwrap_or(got),
                c.ok
            ),
        }
    }
}

fn tool_use(name: &str, input: Value) -> ToolUse {
    ToolUse {
        name: name.to_string(),
        input: input.as_object().unwrap().clone(),
    }
}

#[test]
fn tool_read_target_cases() {
    let (path, rng) = tool_read_target(&tool_use("Read", json!({"file_path": "/a/b/c.go"})));
    assert_eq!(path, "/a/b/c.go");
    assert!(rng.is_none());

    let (path, rng) = tool_read_target(&tool_use(
        "Edit",
        json!({"file_path": "/x.go", "old_string": "a", "new_string": "b"}),
    ));
    assert_eq!(path, "/x.go");
    assert!(rng.is_none());

    let (path, rng) = tool_read_target(&tool_use("Bash", json!({"command": "cat foo/bar.txt"})));
    assert_eq!(path, "");
    assert!(rng.is_none());

    let (path, rng) = tool_read_target(&tool_use(
        "Bash",
        json!({"command": "cd /repo && sed -n '5,9p' /repo/main.go"}),
    ));
    assert_eq!(path, "/repo/main.go");
    let r = rng.unwrap();
    assert_eq!((r.from, r.to), (5, 9));

    let (path, rng) = tool_read_target(&tool_use("Bash", json!({"command": "cat /repo/main.go"})));
    assert_eq!(path, "/repo/main.go");
    assert!(rng.is_none());

    let (path, rng) = tool_read_target(&tool_use(
        "Read",
        json!({"file_path": "/a/b/App.tsx", "offset": 100, "limit": 50}),
    ));
    assert_eq!(path, "/a/b/App.tsx");
    let r = rng.unwrap();
    assert_eq!((r.from, r.to), (100, 149));

    let (_, rng) = tool_read_target(&tool_use(
        "Read",
        json!({"file_path": "/a/b/App.tsx", "offset": 200}),
    ));
    let r = rng.unwrap();
    assert_eq!((r.from, r.to), (200, 0));

    let (_, rng) = tool_read_target(&tool_use(
        "Read",
        json!({"file_path": "/a/b/App.tsx", "limit": 50}),
    ));
    let r = rng.unwrap();
    assert_eq!((r.from, r.to), (1, 50));

    let (path, rng) = tool_read_target(&tool_use(
        "Read",
        json!({"file_path": "/a/b/App.tsx", "offset": "garbage"}),
    ));
    assert_eq!(path, "/a/b/App.tsx");
    assert!(rng.is_none());
}

#[test]
fn codex_auth_source_tests() {
    let dir = temp_dir();
    let path = dir.join("auth.json");
    std::fs::write(&path, r#"{"tokens": {"id_token": "eyJ...", "access_token": "at-abc", "refresh_token": "rt-xyz", "account_id": "acc-42"}}"#).unwrap();
    let src = CodexAuthSource::with_path(path.clone());
    let got = src.load().expect("subscription auth");
    assert_eq!(got.access_token, "at-abc");
    assert_eq!(got.account_id, "acc-42");
    let got2 = src.load().unwrap();
    assert!(Arc::ptr_eq(&got, &got2), "expected cached pointer reuse");

    let dir = temp_dir();
    let path = dir.join("auth.json");
    std::fs::write(
        &path,
        r#"{"OPENAI_API_KEY":"sk-abc","auth_mode":"api_key"}"#,
    )
    .unwrap();
    let src = CodexAuthSource::with_path(path);
    assert!(src.load().is_none());

    let src = CodexAuthSource::with_path(temp_dir().join("does-not-exist.json"));
    assert!(src.load().is_none());

    let dir = temp_dir();
    let path = dir.join("auth.json");
    std::fs::write(
        &path,
        r#"{"tokens":{"access_token":"old","account_id":"acc"}}"#,
    )
    .unwrap();
    let src = CodexAuthSource::with_path(path.clone());
    assert_eq!(src.load().unwrap().access_token, "old");
    std::fs::write(
        &path,
        r#"{"tokens":{"access_token":"new","account_id":"acc"}}"#,
    )
    .unwrap();
    let f = std::fs::File::options().write(true).open(&path).unwrap();
    let future = SystemTime::now() + Duration::from_secs(2);
    f.set_times(std::fs::FileTimes::new().set_modified(future))
        .unwrap();
    drop(f);
    assert_eq!(src.load().unwrap().access_token, "new");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn codex_subscription_upstream_cases() {
    let cases = [
        ("https://codex.openai.com", true),
        ("https://codex.openai.com/", true),
        ("https://codex.openai.com/v1", true),
        ("https://CODEX.OPENAI.COM", true),
        ("https://api.openai.com", false),
        ("https://api.openai.com/v1", false),
        ("https://api.anthropic.com", false),
        ("http://localhost:8081", false),
        ("https://codex.openai.com.evil.tld", false),
        ("", false),
    ];
    for (input, want) in cases {
        assert_eq!(
            is_codex_subscription_upstream(input),
            want,
            "input {}",
            input
        );
    }
}

#[test]
fn resolve_upstream_tests() {
    let p = new_test_proxy("https://custom.api.example.com");
    assert_eq!(
        p.resolve_upstream("/", &HeaderMap::new()),
        "https://custom.api.example.com"
    );

    let p = new_test_proxy("");
    assert_eq!(
        p.resolve_upstream("/", &headers_with(&[("x-api-key", "sk-ant-xxx")])),
        ANTHROPIC_API
    );
    assert_eq!(
        p.resolve_upstream(
            "/",
            &headers_with(&[("Authorization", "Bearer sk-openai-xxx")])
        ),
        OPENAI_API
    );
    assert_eq!(p.resolve_upstream("/", &HeaderMap::new()), "");

    let p = new_test_proxy("https://example.com/");
    assert!(!p.resolve_upstream("/", &HeaderMap::new()).ends_with('/'));

    let dir = temp_dir();
    let auth_path = dir.join("auth.json");
    std::fs::write(&auth_path, r#"{"tokens":{"access_token":"tok"}}"#).unwrap();
    let mut p = new_test_proxy("");
    p.codex_auth = Some(CodexAuthSource::with_path(auth_path.clone()));
    assert_eq!(
        p.resolve_upstream("/v1/responses", &HeaderMap::new()),
        CODEX_API
    );
    assert_eq!(
        p.resolve_upstream(
            "/v1/responses",
            &headers_with(&[("Authorization", "Bearer sk-openai-xxx")])
        ),
        OPENAI_API
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn codex_auth_injection_is_opt_in() {
    let mk = |enabled: bool| {
        Proxy::new(Config {
            upstream: String::new(),
            verbose: false,
            logger: Arc::new(Logger::in_memory()),
            registry: Arc::new(Registry::default_registry()),
            dump_dir: String::new(),
            codex_auth: enabled,
        })
    };
    let disabled = mk(false);
    assert!(disabled.codex_auth.is_none());
    assert_eq!(
        disabled.resolve_upstream("/v1/responses", &HeaderMap::new()),
        OPENAI_API
    );
}

#[test]
fn decode_request_body_is_bounded_and_validated() {
    let data = br#"{"ok":true}"#;
    let compressed = zstd::stream::encode_all(&data[..], 1).unwrap();
    let decoded = decode_request_body(&compressed, "zstd")
        .expect("decode ok")
        .expect("zstd output");
    assert_eq!(decoded, data);

    assert!(decode_request_body(b"not zstd", "zstd").unwrap().is_none());
    let oversized = vec![b'a'; MAX_REQUEST_BODY + 1];
    let compressed = zstd::stream::encode_all(&oversized[..], 1).unwrap();
    assert_eq!(
        decode_request_body(&compressed, "zstd").unwrap_err(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

#[test]
fn unsafe_request_paths_are_rejected() {
    assert!(is_safe_request_path("/v1/responses"));
    assert!(is_safe_request_path("/backend-api/codex/responses"));
    assert!(!is_safe_request_path("/v1/../admin"));
    assert!(!is_safe_request_path("/v1/%2e%2e/admin"));
    assert!(!is_safe_request_path("/v1/%2E%2E/admin"));
    assert!(!is_safe_request_path("/v1\\..\\admin"));
    assert!(!is_safe_request_path("relative"));
}

#[test]
fn build_tool_use_map_and_content_tests() {
    let messages = json!([
        {"role": "assistant", "content": [
            {"type": "tool_use", "id": "tu_001", "name": "Bash", "input": {"command": "git status"}}
        ]}
    ]);
    let m = build_tool_use_map(messages.as_array().unwrap());
    let tu = m.get("tu_001").unwrap();
    assert_eq!(tu.name, "Bash");

    let messages = json!([
        {"role": "user", "content": [
            {"type": "tool_use", "id": "tu_bad", "name": "Bash", "input": {}}
        ]}
    ]);
    let m = build_tool_use_map(messages.as_array().unwrap());
    assert!(!m.contains_key("tu_bad"));
    assert!(build_tool_use_map(&[]).is_empty());

    let block = json!({"content": "hello world"})
        .as_object()
        .unwrap()
        .clone();
    assert_eq!(extract_text_content(&block), "hello world");

    let block = json!({"content": [
        {"type": "text", "text": "first"},
        {"type": "text", "text": "second"}
    ]})
    .as_object()
    .unwrap()
    .clone();
    let got = extract_text_content(&block);
    assert!(got.contains("first") && got.contains("second"));

    let block = json!({"content": 42}).as_object().unwrap().clone();
    assert_eq!(extract_text_content(&block), "");

    let mut block = json!({"type": "tool_result", "content": "original"})
        .as_object()
        .unwrap()
        .clone();
    set_text_content(&mut block, "compacted");
    assert_eq!(block["content"], "compacted");

    let mut block =
        json!({"type": "tool_result", "content": [{"type": "text", "text": "original"}]})
            .as_object()
            .unwrap()
            .clone();
    set_text_content(&mut block, "compacted");
    let arr = block["content"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["text"], "compacted");

    let mut block = json!({"type": "tool_result", "content": [
        {"type": "text", "text": "block one"},
        {"type": "text", "text": "block two"},
        {"type": "text", "text": "block three"}
    ]})
    .as_object()
    .unwrap()
    .clone();
    set_text_content(&mut block, "compacted");
    let arr = block["content"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["text"], "compacted");
}

fn build_request_body(
    tool_use_id: &str,
    tool_name: &str,
    input: Value,
    raw_output: &str,
) -> Vec<u8> {
    let body = json!({
        "model": "claude-opus-4-5",
        "messages": [
            {"role": "assistant", "content": [
                {"type": "tool_use", "id": tool_use_id, "name": tool_name, "input": input}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": tool_use_id, "content": raw_output}
            ]}
        ]
    });
    serde_json::to_vec(&body).unwrap()
}

fn build_responses_request_body(
    call_id: &str,
    tool_type: &str,
    tool_name: &str,
    raw_input: &str,
    raw_output: &str,
) -> Vec<u8> {
    let mut call = json!({"type": tool_type, "call_id": call_id, "name": tool_name});
    if tool_type == "function_call" {
        call["arguments"] = json!(raw_input);
    } else {
        call["input"] = json!(raw_input);
    }
    let out_type = tool_type.replacen("call", "call_output", 1);
    let body = json!({
        "model": "gpt-5.4",
        "input": [
            call,
            {"type": out_type, "call_id": call_id, "output": raw_output}
        ]
    });
    serde_json::to_vec(&body).unwrap()
}

#[test]
fn process_request_anthropic_cases() {
    let p = new_test_proxy("https://example.com");
    let raw_status = "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n\tmodified:   bar.go\n\nno changes added to commit\n";
    let body = build_request_body("tu_1", "Bash", json!({"command": "git status"}), raw_status);
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/messages", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results.len(), 1);
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "git_status");
    assert!(tr.compacted_chars < tr.original_chars);

    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let compacted = out["messages"][1]["content"][0]["content"]
        .as_str()
        .unwrap();
    assert!(!compacted.contains("(use \"git add\""));

    let body = json!({"messages": [
        {"role": "assistant", "content": [{"type": "tool_use", "id": "tu_err", "name": "Bash", "input": {"command": "git status"}}]},
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu_err", "is_error": true, "content": "permission denied"}]}
    ]});
    let raw = serde_json::to_vec(&body).unwrap();
    let (_, entry) = p.process_request(&raw, "POST", "/v1/messages", "application/json");
    assert!(entry.map(|e| e.tool_results.is_empty()).unwrap_or(true));

    let body = b"{\"messages\":[]}";
    let (out, entry) = p.process_request(body, "GET", "/v1/messages", "application/json");
    assert!(entry.is_none());
    assert_eq!(out, body);

    let body = b"{\"model\":\"claude-opus-4-5\"}";
    let (out, entry) = p.process_request(body, "POST", "/v1/messages", "application/json");
    assert!(entry.is_none());
    assert_eq!(out, body);

    let body = json!({"messages": [
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu_orphan", "content": "some output"}]}
    ]});
    let raw = serde_json::to_vec(&body).unwrap();
    let (_, entry) = p.process_request(&raw, "POST", "/v1/messages", "application/json");
    assert!(entry.map(|e| e.tool_results.is_empty()).unwrap_or(true));
}

#[test]
fn process_request_responses_cases() {
    let p = new_test_proxy("https://example.com");
    let raw_status = "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n";
    let body = build_responses_request_body(
        "call_1",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        raw_status,
    );
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results.len(), 1);
    assert_eq!(entry.tool_results[0].tool_name, "Bash");
    assert_eq!(entry.tool_results[0].compactor, "git_status");

    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let compacted = out["input"][1]["output"].as_str().unwrap();
    assert!(!compacted.contains("(use \"git add\""));

    let raw_status = "Chunk ID: abc123\nWall time: 0.05 seconds\nProcess exited with code 0\nOriginal token count: 80\nOutput:\nOn branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n";
    let body = build_responses_request_body(
        "call_env",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        raw_status,
    );
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "git_status");
    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let compacted = out["input"][1]["output"].as_str().unwrap();
    assert!(compacted.starts_with("Chunk ID: abc123"), "{}", compacted);
    assert!(compacted.contains("Output:\n"));
    assert!(!compacted.contains("(use \"git add\""));
    assert!(compacted.len() < raw_status.len());

    let mut b = String::from("total 48\n");
    for i in 0..30 {
        b.push_str(&format!(
            "-rw-r--r--  1 u  g  {:4} Apr  1 10:00 file{:02}.txt\n",
            100 * (i + 1),
            i
        ));
    }
    let raw = b;
    let body = json!({
        "model": "gpt-5.4",
        "input": [
            {"type": "custom_tool_call", "call_id": "call_2", "name": "exec_command", "input": "ls -la"},
            {"type": "custom_tool_call_output", "call_id": "call_2", "output": [{"type": "input_text", "text": raw}]}
        ]
    });
    let body_bytes = serde_json::to_vec(&body).unwrap();
    let (new_body, entry) =
        p.process_request(&body_bytes, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "ls");
    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let got = out["input"][1]["output"][0]["text"].as_str().unwrap();
    assert!(!got.contains("total 48"), "{}", got);
    assert_ne!(got, raw);
}

fn build_anthropic_history_body(n: usize, last_is_tool_result: bool) -> Vec<u8> {
    let mut msgs: Vec<Value> = vec![json!({"role": "user", "content": "kick off"})];
    for i in 1..=n {
        let tool_id = format!("tu_{}", i);
        msgs.push(json!({"role": "assistant", "content": [
            {"type": "tool_use", "id": tool_id, "name": "Bash", "input": {"command": "git status"}}
        ]}));
        msgs.push(json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tool_id, "content": "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n"}
        ]}));
    }
    if !last_is_tool_result {
        msgs.push(json!({"role": "user", "content": "follow-up question with no tool"}));
    }
    serde_json::to_vec(&json!({"model": "claude-opus-4-5", "messages": msgs})).unwrap()
}

fn build_responses_history_body(n: usize) -> Vec<u8> {
    let mut input: Vec<Value> =
        vec![json!({"type": "message", "role": "user", "content": "kick off"})];
    for i in 1..=n {
        let call_id = format!("call_{}", i);
        input.push(json!({"type": "function_call", "call_id": call_id, "name": "exec_command", "arguments": r#"{"cmd":"git status"}"#}));
        input.push(json!({"type": "function_call_output", "call_id": call_id, "output": "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n"}));
    }
    serde_json::to_vec(&json!({"model": "gpt-5.4", "input": input})).unwrap()
}

#[test]
fn telemetry_only_trailing_turn() {
    let p = new_test_proxy("https://example.com");
    let body = build_anthropic_history_body(4, true);
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/messages", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results.len(), 1);
    assert_eq!(entry.tool_results[0].tool_use_id, "tu_4");
    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let mut compacted_count = 0;
    for msg in out["messages"].as_array().unwrap() {
        if msg["role"] != "user" {
            continue;
        }
        if let Some(content) = msg["content"].as_array() {
            for blk in content {
                if blk["type"] != "tool_result" {
                    continue;
                }
                let text = blk["content"].as_str().unwrap_or("");
                if text.is_empty() || text.contains("(use \"git add") {
                    continue;
                }
                compacted_count += 1;
            }
        }
    }
    assert_eq!(compacted_count, 1);
    let raw_history = out["messages"][2]["content"][0]["content"]
        .as_str()
        .unwrap();
    assert!(
        raw_history.contains("(use \"git add"),
        "historical output must stay raw: {}",
        raw_history
    );
    let last_turn = out["messages"][8]["content"][0]["content"]
        .as_str()
        .unwrap();
    assert!(!last_turn.contains("(use \"git add"), "{}", last_turn);

    let body = build_anthropic_history_body(2, false);
    let (_, entry) = p.process_request(&body, "POST", "/v1/messages", "application/json");
    assert!(entry.map(|e| e.tool_results.is_empty()).unwrap_or(true));

    let body = build_responses_history_body(5);
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results.len(), 1);
    assert_eq!(entry.tool_results[0].tool_use_id, "call_5");
    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let mut compacted_count = 0;
    for it in out["input"].as_array().unwrap() {
        if it["type"] != "function_call_output" {
            continue;
        }
        let text = it["output"].as_str().unwrap_or("");
        if text.is_empty() || text.contains("(use \"git add") {
            continue;
        }
        compacted_count += 1;
    }
    assert_eq!(compacted_count, 1);
    let raw_history = out["input"][2]["output"].as_str().unwrap();
    assert!(
        raw_history.contains("(use \"git add"),
        "historical output must stay raw: {}",
        raw_history
    );
    let last = out["input"].as_array().unwrap().last().unwrap();
    let last_text = last["output"].as_str().unwrap();
    assert!(!last_text.contains("(use \"git add"), "{}", last_text);

    let mut follow_up: Value = serde_json::from_slice(&build_responses_history_body(2)).unwrap();
    follow_up["input"].as_array_mut().unwrap().push(json!({
        "type": "message",
        "role": "user",
        "content": "follow-up question with no tool"
    }));
    let raw = serde_json::to_vec(&follow_up).unwrap();
    let (out, entry) = p.process_request(&raw, "POST", "/v1/responses", "application/json");
    assert_eq!(out, raw);
    assert!(entry.map(|e| e.tool_results.is_empty()).unwrap_or(true));
}

#[test]
fn savings_threshold_skips_tiny_rewrites() {
    assert!(!savings_reach_threshold(100, 85));
    assert!(!savings_reach_threshold(10, 10));
    assert!(!savings_reach_threshold(10, 20));
    assert!(savings_reach_threshold(100, 84));
}

#[test]
fn recall_hint_is_added_only_for_truncated_output_with_saving_room() {
    let raw = format!("{}middle\n", "line\n".repeat(200));
    let compacted = format!(
        "{}... omitted 100 lines ...\n{}",
        "line\n".repeat(20),
        "line\n".repeat(20)
    );
    let (got, archived_id) = archive_compaction(&raw, compacted.clone()).unwrap();
    assert!(got.starts_with(&compacted));
    let id = got
        .split_once("tks recall ")
        .and_then(|(_, rest)| rest.strip_suffix(']'))
        .expect("recall id in hint");
    assert_eq!(id.len(), 16);
    assert_eq!(id, archived_id);
    assert_eq!(crate::recall::load(id).unwrap(), raw);

    let plain = "compacted without marker".to_string();
    let (plain_out, plain_id) = archive_compaction(&raw, plain.clone()).unwrap();
    assert_eq!(plain_out, plain);
    assert_eq!(plain_id, crate::recall::content_id(&raw));
    assert_eq!(crate::recall::load(&plain_id).unwrap(), raw);

    let close = "... omitted 1 lines ...\nshort";
    let tiny_raw = format!("{}xxxxxxxxxx", close);
    let (tiny_out, tiny_id) = archive_compaction(&tiny_raw, close.to_string()).unwrap();
    assert_eq!(tiny_out, close);
    assert_eq!(tiny_id, crate::recall::content_id(&tiny_raw));
    assert_eq!(crate::recall::load(&tiny_id).unwrap(), tiny_raw);
}

#[test]
fn omission_markers_require_digits_and_expected_suffix() {
    assert!(has_omission_marker("... omitted 20 lines ...\nfoo"));
    assert!(has_omission_marker("\t... +40 more commits\n"));
    assert!(has_omission_marker("- ... +7 more failures"));
    assert!(has_omission_marker("... omitted 1 lines ..."));
    assert!(!has_omission_marker("... omitted many lines"));
    assert!(!has_omission_marker("... omitted 20 line"));
    assert!(!has_omission_marker("... + more commits"));
    assert!(!has_omission_marker("... +40 fewer commits"));
    assert!(!has_omission_marker("text ... + other prose"));
    assert!(!has_omission_marker("... omitted 20 linesx"));
}

#[test]
fn accepted_rewrite_records_recall_id_and_archives_original() {
    let p = new_test_proxy("https://example.com");
    let raw = git_status_output();
    let body = build_responses_request_body(
        "call_archive",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &raw,
    );
    let (_, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "git_status");
    assert_eq!(tr.recall_id, crate::recall::content_id(&raw));
    assert_eq!(crate::recall::load(&tr.recall_id).unwrap(), raw);
    let json = serde_json::to_value(tr).unwrap();
    assert_eq!(json["recall_id"], tr.recall_id);
}

#[test]
fn passthrough_rewrite_has_no_recall_id() {
    let p = new_test_proxy("https://example.com");
    let body = build_responses_request_body(
        "call_plain",
        "function_call",
        "exec_command",
        r#"{"cmd":"echo hi"}"#,
        "hi\n",
    );
    let (_, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "passthrough");
    assert!(entry.tool_results[0].recall_id.is_empty());
    assert!(serde_json::to_value(&entry.tool_results[0])
        .unwrap()
        .get("recall_id")
        .is_none());
}

#[test]
fn archive_failure_falls_back_to_raw_and_records_error() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let blocked = dir.join("blocked-as-archive-dir");
    std::fs::write(&blocked, "not a directory").unwrap();
    let previous = crate::recall::set_test_dir(Some(blocked));

    let p = new_test_proxy("https://example.com");
    let raw = git_status_output();
    let body = build_responses_request_body(
        "call_archive_fail",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &raw,
    );
    let (out, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    crate::recall::set_test_dir(previous);

    assert_eq!(out, body);
    let entry = entry.expect("entry");
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "recall_failed");
    assert_eq!(tr.original_chars, raw.len());
    assert_eq!(tr.compacted_chars, raw.len());
    assert_eq!(tr.saving_pct, 0);
    assert!(tr.recall_id.is_empty());
    assert!(!tr.recall_error.is_empty());
    let json = serde_json::to_value(tr).unwrap();
    assert!(json.get("recall_id").is_none());
    assert_eq!(json["recall_error"], tr.recall_error);
}

#[test]
fn archive_failure_in_anthropic_falls_back_to_raw() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let blocked = dir.join("blocked-as-archive-dir");
    std::fs::write(&blocked, "not a directory").unwrap();
    let previous = crate::recall::set_test_dir(Some(blocked));

    let p = new_test_proxy("https://example.com");
    let raw = git_status_output();
    let body = build_request_body(
        "tu_archive_fail",
        "Bash",
        json!({"command": "git status"}),
        &raw,
    );
    let (out, entry) = p.process_request(&body, "POST", "/v1/messages", "application/json");
    crate::recall::set_test_dir(previous);

    assert_eq!(out, body);
    let entry = entry.expect("entry");
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "recall_failed");
    assert_eq!(tr.compacted_chars, raw.len());
    assert!(tr.recall_id.is_empty());
    assert!(!tr.recall_error.is_empty());
}

#[test]
fn cache_session_key_prefers_explicit_keys() {
    assert_eq!(
        cache_session_key(&json!({"prompt_cache_key": " k1 "}), "/repo"),
        "key:k1"
    );
    assert_eq!(
        cache_session_key(&json!({"session_id": "s1"}), "/repo"),
        "key:s1"
    );
    assert_eq!(cache_session_key(&json!({}), "/repo"), "cwd:/repo");
    assert_eq!(cache_session_key(&json!({}), ""), "default");
}

#[test]
fn cache_breaker_bypasses_compaction_after_repeated_misses() {
    use super::cache_usage::CacheUsage;
    let p = new_test_proxy("https://example.com");
    let body = build_responses_request_body(
        "call_breaker",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &git_status_output(),
    );
    let now = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    {
        let mut guard = p.cache_guard.lock().unwrap();
        guard.observe(
            "default",
            CacheUsage {
                prompt_tokens: 5000,
                cached_tokens: 4000,
            },
            true,
            now,
        );
        guard.observe(
            "default",
            CacheUsage {
                prompt_tokens: 5000,
                cached_tokens: 0,
            },
            true,
            now + 1,
        );
        guard.observe(
            "default",
            CacheUsage {
                prompt_tokens: 5000,
                cached_tokens: 0,
            },
            true,
            now + 2,
        );
    }
    let (out, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    assert_eq!(out, body);
    let entry = entry.expect("entry");
    assert!(entry.tool_results.is_empty());
}

async fn counted_echo(State(hits): State<Arc<AtomicUsize>>, req: AxumRequest) -> Response {
    hits.fetch_add(1, Ordering::SeqCst);
    let bytes = axum::body::to_bytes(req.into_body(), usize::MAX)
        .await
        .unwrap();
    Response::builder()
        .header("content-type", "application/json")
        .body(Body::from(bytes))
        .unwrap()
}

async fn echo(req: AxumRequest) -> Response {
    let bytes = axum::body::to_bytes(req.into_body(), usize::MAX)
        .await
        .unwrap();
    Response::builder()
        .header("content-type", "application/json")
        .body(Body::from(bytes))
        .unwrap()
}

#[tokio::test]
async fn handler_forwards_to_upstream() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().fallback(echo);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let p = new_test_proxy(&format!("http://{}", addr));
    let raw_status = "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add\" to stage)\n\tmodified: file.go\n".repeat(5);
    let req_body = build_request_body(
        "tu_h1",
        "Bash",
        json!({"command": "git status"}),
        &raw_status,
    );

    let req = AxumRequest::builder()
        .method("POST")
        .uri("/v1/messages")
        .header("content-type", "application/json")
        .header("x-api-key", "sk-ant-test")
        .body(Body::from(req_body))
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let forwarded: Value = serde_json::from_slice(&bytes).unwrap();
    let compacted = forwarded["messages"][1]["content"][0]["content"]
        .as_str()
        .unwrap();
    assert!(!compacted.contains("(use \"git add\""), "{}", compacted);
    assert!(compacted.len() < raw_status.len());
}

#[tokio::test]
async fn handler_records_cache_usage_from_json_response() {
    let upstream_body = r#"{"id":"resp_1","usage":{"input_tokens":1000,"input_tokens_details":{"cached_tokens":750},"output_tokens":20}}"#;
    let app = Router::new().fallback(move || async move {
        Response::builder()
            .header("content-type", "application/json")
            .body(Body::from(upstream_body))
            .unwrap()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let (p, logger) = new_test_proxy_with_logger(&format!("http://{}", addr));
    let req_body = build_responses_request_body(
        "call_usage",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &git_status_output(),
    );
    let req = AxumRequest::builder()
        .method("POST")
        .uri("/v1/responses")
        .header("content-type", "application/json")
        .body(Body::from(req_body))
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), upstream_body.as_bytes());

    let entries = logger.captured();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].prompt_tokens, 1000);
    assert_eq!(entries[0].cached_tokens, 750);
    assert_eq!(entries[0].cache_hit_pct, 75);
    let json = serde_json::to_value(&entries[0]).unwrap();
    assert_eq!(json["prompt_tokens"], 1000);
    assert_eq!(json["cached_tokens"], 750);
    assert_eq!(json["cache_hit_pct"], 75);
}

#[tokio::test]
async fn handler_records_cache_usage_from_sse_response() {
    let sse = concat!(
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":2000,\"input_tokens_details\":{\"cached_tokens\":1500}}}}\n\n"
    );
    let app = Router::new().fallback(move || async move {
        Response::builder()
            .header("content-type", "text/event-stream")
            .body(Body::from(sse))
            .unwrap()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let (p, logger) = new_test_proxy_with_logger(&format!("http://{}", addr));
    let req_body = build_responses_request_body(
        "call_sse",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &git_status_output(),
    );
    let req = AxumRequest::builder()
        .method("POST")
        .uri("/v1/responses")
        .header("content-type", "application/json")
        .body(Body::from(req_body))
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), sse.as_bytes());

    let entries = logger.captured();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].prompt_tokens, 2000);
    assert_eq!(entries[0].cached_tokens, 1500);
    assert_eq!(entries[0].cache_hit_pct, 75);
}

#[tokio::test]
async fn handler_decodes_zstd_request_and_drops_content_encoding() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_encoding: Arc<std::sync::Mutex<Option<String>>> =
        Arc::new(std::sync::Mutex::new(None));
    let seen = seen_encoding.clone();
    let app = Router::new().fallback(move |req: AxumRequest| {
        let seen = seen.clone();
        async move {
            let enc = req
                .headers()
                .get("content-encoding")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            *seen.lock().unwrap() = enc;
            echo(req).await
        }
    });
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let p = new_test_proxy(&format!("http://{}", addr));
    let raw_status = git_status_output();
    let req_body = build_responses_request_body(
        "call_zstd",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &raw_status,
    );
    let compressed = zstd::stream::encode_all(&req_body[..], 3).unwrap();
    let req = AxumRequest::builder()
        .method("POST")
        .uri("/backend-api/codex/responses")
        .header("content-type", "application/json")
        .header("content-encoding", "zstd")
        .body(Body::from(compressed))
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(seen_encoding.lock().unwrap().as_deref(), None);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let forwarded: Value = serde_json::from_slice(&bytes).unwrap();
    let output = forwarded["input"][1]["output"].as_str().unwrap();
    assert!(!output.contains("(use \"git add\""), "{}", output);
    assert!(output.len() < raw_status.len());

    let malformed = b"not-zstd-bytes".to_vec();
    let req = AxumRequest::builder()
        .method("POST")
        .uri("/v1/responses")
        .header("content-type", "application/json")
        .header("content-encoding", "zstd")
        .body(Body::from(malformed.clone()))
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(seen_encoding.lock().unwrap().as_deref(), Some("zstd"));
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), malformed.as_slice());
}

#[tokio::test]
async fn handler_no_upstream_and_upstream_error() {
    let p = new_test_proxy("");
    let req = AxumRequest::builder()
        .method("GET")
        .uri("/v1/models")
        .body(Body::empty())
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let p = new_test_proxy(&format!("http://{}", addr));
    let req_body = build_request_body("tu_x", "Bash", json!({"command": "ls"}), "file.txt\n");
    let req = AxumRequest::builder()
        .method("POST")
        .uri("/v1/messages")
        .header("content-type", "application/json")
        .body(Body::from(req_body))
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
}

fn responses_request(p: &Proxy, body: Value) -> (Vec<u8>, Option<crate::telemetry::Entry>) {
    p.process_request(
        &serde_json::to_vec(&body).unwrap(),
        "POST",
        "/v1/responses",
        "application/json",
    )
}

fn responses_output_text(body: &[u8]) -> String {
    let out: Value = serde_json::from_slice(body).unwrap();
    let output = &out["input"][1]["output"];
    output
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| output[0]["text"].as_str().unwrap_or("").to_string())
}

fn code_mode_request(
    p: &Proxy,
    js: &str,
    raw_output: &str,
) -> (Vec<u8>, Option<crate::telemetry::Entry>) {
    responses_request(
        p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "custom_tool_call", "call_id": "call_exec", "name": "exec", "input": js},
                {"type": "custom_tool_call_output", "call_id": "call_exec",
                 "output": [{"type": "input_text", "text": raw_output}]}
            ]
        }),
    )
}

fn mvn_output() -> String {
    let mut s = String::from("[INFO] Scanning for projects...\n");
    for i in 0..20 {
        s.push_str(&format!(
            "Downloading from central: https://repo.example/artifact-{}.jar\n",
            i
        ));
    }
    s.push_str("[INFO] --- maven-surefire-plugin:3.2.5:test @ app ---\n");
    s.push_str("[INFO] Running com.example.AppTest\n");
    s.push_str(
        "[INFO] Tests run: 12, Failures: 0, Errors: 0, Skipped: 0 - in com.example.AppTest\n",
    );
    s.push_str("[INFO] Tests run: 12, Failures: 0, Errors: 0, Skipped: 0\n");
    s.push_str("[INFO] BUILD SUCCESS\n");
    s
}

fn git_status_output() -> String {
    let mut s = String::from("On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n");
    for i in 0..10 {
        s.push_str(&format!("\tmodified:   src/file{:02}.go\n", i));
    }
    s
}

#[test]
fn code_mode_exec_matches_and_passthrough() {
    let p = new_test_proxy("https://example.com");
    let raw = mvn_output();
    let (body, entry) = code_mode_request(
        &p,
        r#"const r = await tools.exec_command({"cmd":"mvn test"});"#,
        &raw,
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results.len(), 1);
    assert_eq!(entry.tool_results[0].tool_name, "Bash");
    assert_eq!(entry.tool_results[0].compactor, "mvn");
    let got = responses_output_text(&body);
    assert!(got.contains("BUILD SUCCESS"), "{}", got);
    assert!(got.contains("Tests run: 12"), "{}", got);
    assert!(!got.contains("Downloading from "), "{}", got);
    assert!(got.len() < raw.len());

    let raw = git_status_output();
    let (body, entry) = code_mode_request(
        &p,
        r#"const r = await tools.exec_command({cmd:"git status"});"#,
        &raw,
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "git_status");
    let got = responses_output_text(&body);
    assert!(got.contains("On branch main"), "{}", got);
    assert!(!got.contains("(use \"git add"), "{}", got);
    assert!(got.len() < raw.len());

    let multi_js = concat!(
        "const a = await tools.exec_command({\"cmd\":\"git status\"});\n",
        "const b = await tools.exec_command({\"cmd\":\"mvn test\"});",
    );
    let (body, entry) = code_mode_request(&p, multi_js, &raw);
    assert_eq!(entry.unwrap().tool_results[0].compactor, "passthrough");
    assert_eq!(responses_output_text(&body), raw);

    let parallel_mcp = concat!(
        "const a = tools.mcp__opsmaxx__execute_command({\"command\":\"systemctl status app\"});\n",
        "const b = tools.mcp__opsmaxx__execute_command({\"command\":\"mvn test\"});\n",
        "await Promise.all([a, b]);",
    );
    let (body, entry) = code_mode_request(&p, parallel_mcp, &raw);
    assert_eq!(entry.unwrap().tool_results[0].compactor, "passthrough");
    assert_eq!(responses_output_text(&body), raw);

    let (_, entry) = code_mode_request(&p, "const x = 1;", &raw);
    assert_eq!(entry.unwrap().tool_results[0].compactor, "passthrough");
}

#[test]
fn code_mode_envelope_compacts_body_only() {
    let p = new_test_proxy("https://example.com");
    let body_text = git_status_output();
    let raw = format!(
        "Script completed\nWall time: 0.05 seconds\nOriginal token count: {}\nOutput:\n{}",
        body_text.len(),
        body_text
    );
    let (new_body, entry) = code_mode_request(
        &p,
        r#"const r = await tools.exec_command({"cmd":"git status"});"#,
        &raw,
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "git_status");
    let got = responses_output_text(&new_body);
    assert!(got.starts_with("Script completed\n"), "{}", got);
    assert!(got.contains("Output:\n"), "{}", got);
    assert!(!got.contains("(use \"git add"), "{}", got);
    assert!(got.len() < raw.len());
}

#[test]
fn mcp_remote_shell_and_business_results() {
    let p = new_test_proxy("https://example.com");

    let mut units = String::from("stdout:\n");
    for i in 0..60 {
        units.push_str(&format!("● unit-{:02}.service - My Service {}\n", i, i));
    }
    let raw = serde_json::to_string(&json!({
        "content": [{"type": "text", "text": units}]
    }))
    .unwrap();
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_mcp1",
                 "name": "mcp__opsmaxx__execute_command",
                 "arguments": r#"{"command":"systemctl status myapp"}"#},
                {"type": "function_call_output", "call_id": "call_mcp1", "output": raw}
            ]
        }),
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "systemctl");
    let got = responses_output_text(&body);
    assert!(got.contains("stdout:"), "{}", got);
    assert!(got.contains("+20 more units"), "{}", got);
    assert!(got.len() < raw.len());

    let mvn_raw = format!("stdout:\n{}", mvn_output());
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_mcp2",
                 "name": "mcp__opsmaxx__execute_command",
                 "arguments": r#"{"command":"mvn test"}"#},
                {"type": "function_call_output", "call_id": "call_mcp2", "output": mvn_raw}
            ]
        }),
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "mvn");
    let got = responses_output_text(&body);
    assert!(got.contains("BUILD SUCCESS"), "{}", got);
    assert!(!got.contains("Downloading from "), "{}", got);
    assert!(got.len() < mvn_raw.len());

    let no_cmd = "connection established to prod01\n".repeat(5);
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_mcp3",
                 "name": "mcp__opsmaxx__execute_command",
                 "arguments": r#"{"host":"prod01"}"#},
                {"type": "function_call_output", "call_id": "call_mcp3", "output": no_cmd}
            ]
        }),
    );
    assert_eq!(entry.unwrap().tool_results[0].compactor, "passthrough");
    assert_eq!(responses_output_text(&body), no_cmd);

    let business = r#"{"memories":[{"id":"m1","text":"deploy notes"}]}"#;
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_mcp4",
                 "name": "mcp__memory__search",
                 "arguments": r#"{"query":"deploy"}"#},
                {"type": "function_call_output", "call_id": "call_mcp4", "output": business}
            ]
        }),
    );
    assert_eq!(entry.unwrap().tool_results[0].compactor, "passthrough");
    assert_eq!(responses_output_text(&body), business);
}

#[test]
fn direct_mode_read_bodies_and_log_tail() {
    let p = new_test_proxy("https://example.com");

    let compound = format!("[INFO] starting\n{}", "src/file.go: ok\n".repeat(90));
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_compound",
                 "name": "exec_command", "arguments": r#"{"cmd":"echo start; mvn test"}"#},
                {"type": "function_call_output", "call_id": "call_compound", "output": compound}
            ]
        }),
    );
    assert_eq!(entry.unwrap().tool_results[0].compactor, "passthrough");
    assert_eq!(responses_output_text(&body), compound);

    let file_body = format!(
        "pub fn main() {{\n{}\n}}\n",
        "    println!(\"line\");\n".repeat(100)
    );
    for cmd in [
        "cat pom.xml",
        "sed -n '1,80p' src/main/java/App.java",
        "tail -n 40 src/main.rs",
    ] {
        let (body, entry) = responses_request(
            &p,
            json!({
                "model": "gpt-5.4",
                "input": [
                    {"type": "function_call", "call_id": "call_read",
                     "name": "exec_command", "arguments": json!({"cmd": cmd}).to_string()},
                    {"type": "function_call_output", "call_id": "call_read", "output": file_body}
                ]
            }),
        );
        assert_eq!(
            entry.unwrap().tool_results[0].compactor,
            "passthrough",
            "cmd {}",
            cmd
        );
        assert_eq!(responses_output_text(&body), file_body, "cmd {}", cmd);
    }

    let mut log_body = String::new();
    for i in 0..60 {
        log_body.push_str(&format!("2026-12-25 INFO worker tick {}\n", i));
    }
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_tail",
                 "name": "exec_command", "arguments": r#"{"cmd":"tail -n 200 app.log"}"#},
                {"type": "function_call_output", "call_id": "call_tail", "output": log_body}
            ]
        }),
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "log_tail");
    let got = responses_output_text(&body);
    assert!(got.contains("... omitted 20 lines ..."), "{}", got);
    assert!(got.contains("worker tick 59"), "{}", got);
    assert!(got.len() < log_body.len());
}

#[test]
fn malformed_json_returns_raw_and_entry_records_level() {
    let malformed = b"{not json";
    let p = new_test_proxy("https://example.com");
    let (out, entry) = p.process_request(malformed, "POST", "/v1/responses", "application/json");
    assert_eq!(out, malformed);
    assert!(entry.is_none());

    let cfg = Config {
        upstream: "https://example.com".to_string(),
        verbose: false,
        logger: Arc::new(Logger::in_memory()),
        registry: Arc::new(
            Registry::default_registry()
                .with_level(crate::compact::CompressionLevel::parse_i64(3).unwrap()),
        ),
        dump_dir: String::new(),
        codex_auth: false,
    };
    let mut p = Proxy::new(cfg);
    p.codex_auth = None;
    let body = build_responses_request_body(
        "call_lvl",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &git_status_output(),
    );
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.level, 3);
    let json_line = serde_json::to_string(&entry).unwrap();
    assert!(json_line.contains("\"level\":3"), "{}", json_line);
    assert!(new_body.len() < body.len());
}

#[test]
fn wait_and_write_stdin_passthrough() {
    let p = new_test_proxy("https://example.com");
    let cases = [
        (
            "wait",
            r#"{"duration_ms":5000}"#,
            "Chunk ID: abc\nWall time: 5.0 seconds\nOriginal token count: 12\nOutput:\nOn branch main\nChanges not staged for commit:\n",
        ),
        (
            "write_stdin",
            r#"{"chars":"\u0003","yield_time_ms":1000}"#,
            "Chunk ID: def\nWall time: 0.1 seconds\nOriginal token count: 12\nOutput:\nOn branch main\nChanges not staged for commit:\n",
        ),
    ];
    for (name, args, raw) in cases {
        let (body, entry) = responses_request(
            &p,
            json!({
                "model": "gpt-5.4",
                "input": [
                    {"type": "function_call", "call_id": "c", "name": name, "arguments": args},
                    {"type": "function_call_output", "call_id": "c", "output": raw}
                ]
            }),
        );
        let entry = entry.expect("entry");
        assert_eq!(
            entry.tool_results[0].compactor, "passthrough",
            "tool {}",
            name
        );
        assert_eq!(responses_output_text(&body), raw, "tool {}", name);
    }
}

#[test]
fn code_mode_single_mcp_remote_command_compacts() {
    let p = new_test_proxy("https://example.com");
    let raw = mvn_output();
    let (body, entry) = code_mode_request(
        &p,
        r#"const r = await tools.mcp__opsmaxx__execute_command({"command":"mvn test"});"#,
        &raw,
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "mvn");
    let got = responses_output_text(&body);
    assert!(got.contains("BUILD SUCCESS"), "{}", got);
    assert!(got.contains("Tests run: 12"), "{}", got);
    assert!(!got.contains("Downloading from "), "{}", got);
    assert!(got.len() < raw.len());
}

#[test]
fn direct_mode_exec_command_mvn_compacts() {
    let p = new_test_proxy("https://example.com");
    let raw = mvn_output();
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_mvn",
                 "name": "exec_command", "arguments": r#"{"cmd":"mvn test"}"#},
                {"type": "function_call_output", "call_id": "call_mvn", "output": raw}
            ]
        }),
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].tool_name, "Bash");
    assert_eq!(entry.tool_results[0].compactor, "mvn");
    assert!(entry.tool_results[0].compacted_chars < entry.tool_results[0].original_chars);
    let got = responses_output_text(&body);
    assert!(got.contains("BUILD SUCCESS"), "{}", got);
    assert!(got.contains("Tests run: 12"), "{}", got);
    assert!(!got.contains("Downloading from "), "{}", got);
    assert!(got.len() < raw.len());
}

#[test]
fn direct_mode_compound_echo_separated_compacts() {
    let p = new_test_proxy("https://example.com");
    let git = git_status_output();
    let mut ls = String::from("total 120\n");
    for i in 0..120 {
        ls.push_str(&format!(
            "-rw-r--r-- 1 u g 100 Apr 1 10:00 file{:03}.txt\n",
            i
        ));
    }
    let raw = format!("{}---\n{}", git, ls);
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_compound",
                 "name": "exec_command",
                 "arguments": r#"{"cmd":"git status; echo ---; ls -la"}"#},
                {"type": "function_call_output", "call_id": "call_compound", "output": raw}
            ]
        }),
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].tool_name, "Bash");
    assert_eq!(entry.tool_results[0].compactor, "compound");
    assert!(entry.tool_results[0].compacted_chars < entry.tool_results[0].original_chars);
    let got = responses_output_text(&body);
    assert!(got.contains("---\n"), "{}", got);
    assert!(!got.contains("(use \"git add"), "{}", got);
    assert!(got.len() < raw.len());
}

#[test]
fn compound_inside_codex_envelope_compacts_body_only() {
    let p = new_test_proxy("https://example.com");
    let git = git_status_output();
    let mut ls = String::from("total 120\n");
    for i in 0..120 {
        ls.push_str(&format!(
            "-rw-r--r-- 1 u g 100 Apr 1 10:00 file{:03}.txt\n",
            i
        ));
    }
    let raw = format!(
        "Chunk ID: abc123\nWall time: 0.05 seconds\nProcess exited with code 0\nOriginal token count: 99\nOutput:\n{}---\n{}",
        git, ls
    );
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_env_compound",
                 "name": "exec_command",
                 "arguments": r#"{"cmd":"git status; echo ---; ls -la"}"#},
                {"type": "function_call_output", "call_id": "call_env_compound", "output": raw}
            ]
        }),
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "compound");
    let got = responses_output_text(&body);
    assert!(got.starts_with("Chunk ID: abc123\n"), "{}", got);
    assert!(got.contains("Output:\n"), "{}", got);
    assert!(got.contains("---\n"), "{}", got);
    assert!(!got.contains("(use \"git add"), "{}", got);
    assert!(got.len() < raw.len());
}

#[test]
fn mcp_shell_compound_echo_separated_compacts() {
    let p = new_test_proxy("https://example.com");
    let git = git_status_output();
    let mut ls = String::from("total 120\n");
    for i in 0..120 {
        ls.push_str(&format!(
            "-rw-r--r-- 1 u g 100 Apr 1 10:00 file{:03}.txt\n",
            i
        ));
    }
    let inner = format!("stdout:\n{}===\n{}", git, ls);
    let raw = serde_json::to_string(&json!({
        "content": [{"type": "text", "text": inner}]
    }))
    .unwrap();
    let (body, entry) = responses_request(
        &p,
        json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_mcp_compound",
                 "name": "mcp__opsmaxx__execute_command",
                 "arguments": r#"{"command":"git status; echo ===; ls -la"}"#},
                {"type": "function_call_output", "call_id": "call_mcp_compound", "output": raw}
            ]
        }),
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "compound");
    let got = responses_output_text(&body);
    let parsed: Value = serde_json::from_str(&got).unwrap();
    let text = parsed["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("stdout:\n"), "{}", got);
    assert!(text.contains("===\n"), "{}", got);
    assert!(!text.contains("(use \"git add"), "{}", got);
    assert!(got.len() < raw.len());
}

#[test]
fn code_mode_single_compound_command_compacts() {
    let p = new_test_proxy("https://example.com");
    let git = git_status_output();
    let mut ls = String::from("total 120\n");
    for i in 0..120 {
        ls.push_str(&format!(
            "-rw-r--r-- 1 u g 100 Apr 1 10:00 file{:03}.txt\n",
            i
        ));
    }
    let raw = format!("{}---\n{}", git, ls);
    let (body, entry) = code_mode_request(
        &p,
        r#"const r = await tools.exec_command({"cmd":"git status; echo ---; ls -la"});"#,
        &raw,
    );
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "compound");
    let got = responses_output_text(&body);
    assert!(got.contains("---\n"), "{}", got);
    assert!(!got.contains("(use \"git add"), "{}", got);
    assert!(got.len() < raw.len());
}
#[test]
fn request_entry_records_cwd() {
    let p = new_test_proxy("https://example.com");
    let body = serde_json::to_vec(&json!({
        "model": "gpt-5.4",
        "cwd": " /work/proj ",
        "input": [{"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]}]
    }))
    .unwrap();
    let (_, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    assert_eq!(entry.unwrap().cwd, "/work/proj");

    let body = serde_json::to_vec(&json!({
        "model": "gpt-5.4",
        "input": [{"type": "message", "role": "user", "content": "run in <cwd> /repo/sub </cwd>"}]
    }))
    .unwrap();
    let (_, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    assert_eq!(entry.unwrap().cwd, "/repo/sub");

    let body = serde_json::to_vec(&json!({
        "model": "gpt-5.4",
        "input": [{"type": "message", "role": "user", "content": "no cwd"}]
    }))
    .unwrap();
    let (_, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    assert_eq!(entry.unwrap().cwd, "");
}

#[test]
fn rewrite_responses_string_output_preserves_surrounding_bytes() {
    let p = new_test_proxy("https://example.com");
    let raw_status = git_status_output();
    let expected = compact_expected(&p, "Bash", json!({"command": "git status"}), &raw_status);
    assert_ne!(expected, raw_status);

    let old_token = serde_json::to_string(&raw_status).unwrap();
    let new_token = serde_json::to_string(&expected).unwrap();
    let raw_body = [
        "{\n  \"z_extra\": [1, 2, 3],\n  \"model\": \"gpt-5.4\",\n  \"input\": [\n    {\"type\": \"message\", \"role\": \"user\", \"content\": \"hi\"},\n    {\"type\": \"function_call\", \"call_id\": \"call_1\", \"name\": \"exec_command\", \"arguments\": \"{\\\"cmd\\\":\\\"git status\\\"}\"},\n    {\"type\": \"function_call_output\", \"call_id\": \"call_1\", \"output\": ",
        old_token.as_str(),
        ", \"after_field\": \"keep-me\"}\n  ],\n  \"stream\": false\n}\n",
    ]
    .concat();
    let (new_body, entry) = p.process_request(
        raw_body.as_bytes(),
        "POST",
        "/v1/responses",
        "application/json",
    );
    assert!(entry.is_some());
    assert_eq!(
        String::from_utf8(new_body).unwrap(),
        raw_body.replacen(&old_token, &new_token, 1)
    );
}

#[test]
fn rewrite_responses_custom_tool_array_output_preserves_bytes() {
    let p = new_test_proxy("https://example.com");
    let raw_status = git_status_output();
    let expected = compact_expected(&p, "Bash", json!({"command": "git status"}), &raw_status);
    let old_token = serde_json::to_string(&raw_status).unwrap();
    let new_token = serde_json::to_string(&expected).unwrap();
    let raw_body = [
        "{\"model\":\"gpt-5.4\",\"pad\":\"keep\",\"input\":[",
        "{\"type\":\"custom_tool_call\",\"call_id\":\"call_2\",\"name\":\"exec_command\",\"input\":\"git status\"},",
        "{\"type\":\"custom_tool_call_output\",\"call_id\":\"call_2\",\"output\":[",
        "{\"type\":\"input_text\",\"text\":",
        old_token.as_str(),
        ",\"extra\":\"keep\"}]}],\"tail\":7}",
    ]
    .concat();
    let (new_body, _) = p.process_request(
        raw_body.as_bytes(),
        "POST",
        "/v1/responses",
        "application/json",
    );
    assert_eq!(
        String::from_utf8(new_body).unwrap(),
        raw_body.replacen(&old_token, &new_token, 1)
    );
}

#[test]
fn rewrite_responses_multi_part_array_only_replaces_text_spans() {
    let p = new_test_proxy("https://example.com");
    let raw_first = git_status_output();
    let combined_raw = format!("{}\nsecond text\nthird text", raw_first);
    let first_compacted =
        compact_expected(&p, "Bash", json!({"command": "git status"}), &combined_raw);
    let first_old = serde_json::to_string(&raw_first).unwrap();
    let first_new = serde_json::to_string(&first_compacted).unwrap();
    let second_old = serde_json::to_string("second text").unwrap();
    let third_old = serde_json::to_string("third text").unwrap();
    let image_url = "data:image/png;base64,AAAA";
    let raw_body = [
        "{\"model\":\"gpt-5.4\",\"input\":[",
        "{\"type\":\"custom_tool_call\",\"call_id\":\"call_3\",\"name\":\"exec_command\",\"input\":\"git status\"},",
        "{\"type\":\"custom_tool_call_output\",\"call_id\":\"call_3\",\"output\":[",
        "{\"type\":\"input_text\",\"text\":",
        first_old.as_str(),
        ",\"annotations\":[{\"url\":\"https://example.com\"}]},",
        "{\"type\":\"input_image\",\"image_url\":\"",
        image_url,
        "\",\"detail\":\"high\"},",
        "{\"type\":\"input_text\",\"text\":",
        second_old.as_str(),
        ",\"note\":\"keep-note\"},",
        "{\"type\":\"input_text\",\"text\":",
        third_old.as_str(),
        "}]}],\"end\":\"keep\"}",
    ]
    .concat();
    let (new_body, _) = p.process_request(
        raw_body.as_bytes(),
        "POST",
        "/v1/responses",
        "application/json",
    );
    let expected = raw_body
        .replacen(&first_old, &first_new, 1)
        .replacen(&second_old, "\"\"", 1)
        .replacen(&third_old, "\"\"", 1);
    assert_eq!(String::from_utf8(new_body).unwrap(), expected);

    let out: Value = serde_json::from_str(&expected).unwrap();
    let parts = out["input"][1]["output"].as_array().unwrap();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[0]["text"], first_compacted);
    assert_eq!(parts[0]["annotations"][0]["url"], "https://example.com");
    assert_eq!(parts[1]["type"], "input_image");
    assert_eq!(parts[1]["image_url"], image_url);
    assert_eq!(parts[1]["detail"], "high");
    assert_eq!(parts[2]["text"], "");
    assert_eq!(parts[2]["note"], "keep-note");
    assert_eq!(parts[3]["text"], "");
}

#[test]
fn rewrite_anthropic_tool_result_string_and_array_bytes() {
    let p = new_test_proxy("https://example.com");
    let raw_status = git_status_output();
    let expected = compact_expected(&p, "Bash", json!({"command": "git status"}), &raw_status);
    let old_token = serde_json::to_string(&raw_status).unwrap();
    let new_token = serde_json::to_string(&expected).unwrap();

    let string_body = [
        "{\n  \"max_tokens\": 1024,\n  \"model\": \"claude-opus-4-5\",\n  \"messages\": [\n    ",
        "{\"role\": \"assistant\", \"content\": [{\"type\": \"tool_use\", \"id\": \"tu_1\", \"name\": \"Bash\", \"input\": {\"command\": \"git status\"}}], \"assistant_extra\": \"keep\"},\n    ",
        "{\"role\": \"user\", \"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"tu_1\", \"is_error\": false, \"content\": ",
        old_token.as_str(),
        ", \"cache_control\": {\"type\": \"ephemeral\"}}], \"user_extra\": [1, 2]}\n  ],\n  \"temperature\": 0.2\n}\n",
    ]
    .concat();
    let (new_body, _) = p.process_request(
        string_body.as_bytes(),
        "POST",
        "/v1/messages",
        "application/json",
    );
    let expected_string_body = string_body.replacen(&old_token, &new_token, 1);
    assert_eq!(String::from_utf8(new_body).unwrap(), expected_string_body);
    let out: Value = serde_json::from_str(&expected_string_body).unwrap();
    assert_eq!(out["messages"][1]["content"][0]["content"], expected);
    assert_eq!(out["messages"][1]["content"][0]["tool_use_id"], "tu_1");
    assert_eq!(out["messages"][1]["content"][0]["is_error"], false);
    assert_eq!(out["messages"][0]["assistant_extra"], "keep");
    assert_eq!(out["messages"][1]["user_extra"], json!([1, 2]));

    let array_body = [
        "{\"model\":\"claude-opus-4-5\",\"messages\":[",
        "{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"id\":\"tu_2\",\"name\":\"Bash\",\"input\":{\"command\":\"git status\"}}]},",
        "{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"tu_2\",\"is_error\":false,\"metadata\":{\"k\":\"v\"},\"content\":[",
        "{\"type\":\"text\",\"text\":",
        old_token.as_str(),
        ",\"cache_control\":{\"type\":\"ephemeral\"}}]}]}],\"tail\":\"keep\"}",
    ]
    .concat();
    let (new_body, _) = p.process_request(
        array_body.as_bytes(),
        "POST",
        "/v1/messages",
        "application/json",
    );
    let expected_array_body = array_body.replacen(&old_token, &new_token, 1);
    assert_eq!(String::from_utf8(new_body).unwrap(), expected_array_body);
    let out: Value = serde_json::from_str(&expected_array_body).unwrap();
    let block = &out["messages"][1]["content"][0];
    assert_eq!(block["content"][0]["type"], "text");
    assert_eq!(block["content"][0]["text"], expected);
    assert_eq!(block["content"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(block["metadata"]["k"], "v");
    assert_eq!(block["tool_use_id"], "tu_2");
}

#[test]
fn rewrite_multiple_tool_results_keeps_positions_and_unchanged_output() {
    let p = new_test_proxy("https://example.com");
    let raw_status = git_status_output();
    let raw_diff = concat!(
        "diff --git a/x b/x\n",
        "index 1111111..2222222 100644\n",
        "--- a/x\n",
        "+++ b/x\n",
        "@@ -1 +1 @@\n",
        "-old\n",
        "+new\n",
    );
    let raw_unchanged = "hi\n";
    let status_compacted =
        compact_expected(&p, "Bash", json!({"command": "git status"}), &raw_status);
    let diff_compacted = compact_expected(&p, "Bash", json!({"command": "git diff"}), raw_diff);
    assert_ne!(status_compacted, raw_status);
    assert_ne!(diff_compacted, raw_diff);

    let status_old = serde_json::to_string(&raw_status).unwrap();
    let status_new = serde_json::to_string(&status_compacted).unwrap();
    let diff_old = serde_json::to_string(raw_diff).unwrap();
    let diff_new = serde_json::to_string(&diff_compacted).unwrap();
    let unchanged_token = serde_json::to_string(raw_unchanged).unwrap();

    let raw_body = [
        "{\"model\":\"claude-opus-4-5\",\"messages\":[",
        "{\"role\":\"assistant\",\"content\":[",
        "{\"type\":\"tool_use\",\"id\":\"tu_a\",\"name\":\"Bash\",\"input\":{\"command\":\"git status\"}},",
        "{\"type\":\"tool_use\",\"id\":\"tu_b\",\"name\":\"Bash\",\"input\":{\"command\":\"git diff\"}},",
        "{\"type\":\"tool_use\",\"id\":\"tu_c\",\"name\":\"Bash\",\"input\":{\"command\":\"echo hi\"}}",
        "]},",
        "{\"role\":\"user\",\"content\":[",
        "{\"type\":\"tool_result\",\"tool_use_id\":\"tu_b\",\"content\":",
        diff_old.as_str(),
        "},",
        "{\"type\":\"tool_result\",\"tool_use_id\":\"tu_c\",\"content\":",
        unchanged_token.as_str(),
        "},",
        "{\"type\":\"tool_result\",\"tool_use_id\":\"tu_a\",\"content\":",
        status_old.as_str(),
        "}",
        "]}],\"tail\":\"keep\"}",
    ]
    .concat();
    let (new_body, entry) = p.process_request(
        raw_body.as_bytes(),
        "POST",
        "/v1/messages",
        "application/json",
    );
    let expected_body =
        raw_body
            .replacen(&diff_old, &diff_new, 1)
            .replacen(&status_old, &status_new, 1);
    assert_eq!(String::from_utf8(new_body).unwrap(), expected_body);
    let out: Value = serde_json::from_str(&expected_body).unwrap();
    let content = out["messages"][1]["content"].as_array().unwrap();
    assert_eq!(content[0]["content"], diff_compacted);
    assert_eq!(content[1]["content"], raw_unchanged);
    assert_eq!(content[2]["content"], status_compacted);
    let entry = entry.expect("entry");
    let names: Vec<&str> = entry
        .tool_results
        .iter()
        .map(|tr| tr.compactor.as_str())
        .collect();
    assert_eq!(names, vec!["git_diff", "passthrough", "git_status"]);
}

#[test]
fn rewrite_escapes_special_characters_in_compacted_text() {
    let p = new_test_proxy("https://example.com");
    let mut raw = String::new();
    for i in 0..25 {
        raw.push_str(&format!(
            "abc{:05} feat: \"quoted\" \\ slash 中文 {}\n",
            i, i
        ));
    }
    let compacted = compact_expected(&p, "Bash", json!({"command": "git log --oneline"}), &raw);
    assert!(compacted.contains('"'), "{}", compacted);
    assert!(compacted.contains('\\'), "{}", compacted);
    assert!(compacted.contains('中'), "{}", compacted);
    assert!(compacted.contains('\n'), "{}", compacted);
    let expected = format!(
        "{}\n[token-saver recall: tks recall {}]",
        compacted,
        crate::recall::content_id(&raw)
    );

    let responses_body = build_responses_request_body(
        "call_enc",
        "function_call",
        "exec_command",
        r#"{"cmd":"git log --oneline"}"#,
        &raw,
    );
    let (new_responses, _) =
        p.process_request(&responses_body, "POST", "/v1/responses", "application/json");
    let parsed: Value = serde_json::from_slice(&new_responses).unwrap();
    assert_eq!(parsed["input"][1]["output"], expected);

    let anthropic_body = build_request_body(
        "tu_enc",
        "Bash",
        json!({"command": "git log --oneline"}),
        &raw,
    );
    let (new_anthropic, _) =
        p.process_request(&anthropic_body, "POST", "/v1/messages", "application/json");
    let parsed: Value = serde_json::from_slice(&new_anthropic).unwrap();
    assert_eq!(parsed["messages"][1]["content"][0]["content"], expected);
}

#[test]
fn non_string_tool_outputs_are_not_rewritten_or_recorded() {
    let p = new_test_proxy("https://example.com");
    for output in [json!({"stdout": "hello"}), json!(42)] {
        let body = json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "function_call", "call_id": "call_x", "name": "exec_command", "arguments": "{\"cmd\":\"git status\"}"},
                {"type": "function_call_output", "call_id": "call_x", "output": output}
            ]
        });
        let bytes = serde_json::to_vec(&body).unwrap();
        let (out, entry) = p.process_request(&bytes, "POST", "/v1/responses", "application/json");
        assert_eq!(out, bytes);
        let parsed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed["input"][1]["output"], output);
        let entry = entry.expect("entry");
        assert!(entry.tool_results.is_empty());
    }

    for content in [json!({"text": "hello"}), json!(123)] {
        let body = json!({
            "model": "claude-opus-4-5",
            "messages": [
                {"role": "assistant", "content": [
                    {"type": "tool_use", "id": "tu_x", "name": "Bash", "input": {"command": "git status"}}
                ]},
                {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "tu_x", "content": content}
                ]}
            ]
        });
        let bytes = serde_json::to_vec(&body).unwrap();
        let (out, entry) = p.process_request(&bytes, "POST", "/v1/messages", "application/json");
        assert_eq!(out, bytes);
        let parsed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed["messages"][1]["content"][0]["content"], content);
        let entry = entry.expect("entry");
        assert!(entry.tool_results.is_empty());
    }
}

#[test]
fn rewrite_tool_outputs_returns_none_for_unapplicable_inputs() {
    let original =
        br#"{"input":[{"type":"function_call_output","call_id":"call_1","output":"old"}]}"#;
    let valid = OutputPatch {
        id: "call_1".to_string(),
        kind: OutputKind::Responses,
        new_text: "new".to_string(),
    };
    let missing = OutputPatch {
        id: "missing".to_string(),
        kind: OutputKind::Responses,
        new_text: "new".to_string(),
    };
    assert!(rewrite_tool_outputs(original, std::slice::from_ref(&missing)).is_none());
    assert!(rewrite_tool_outputs(original, &[valid.clone(), missing]).is_none());

    let object_output =
        br#"{"input":[{"type":"function_call_output","call_id":"call_1","output":{"a":1}}]}"#;
    assert!(rewrite_tool_outputs(object_output, std::slice::from_ref(&valid)).is_none());

    let non_string_text =
        br#"{"input":[{"type":"function_call_output","call_id":"call_1","output":[{"type":"input_text","text":5}]}]}"#;
    assert!(rewrite_tool_outputs(non_string_text, std::slice::from_ref(&valid)).is_none());

    let mut invalid_utf8 = original.to_vec();
    let pos = invalid_utf8.windows(3).position(|w| w == b"old").unwrap();
    invalid_utf8[pos] = 0xff;
    assert!(rewrite_tool_outputs(&invalid_utf8, std::slice::from_ref(&valid)).is_none());

    let anthropic_bad = br#"{"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_1","content":7}]}]}"#;
    let anthropic_patch = OutputPatch {
        id: "tu_1".to_string(),
        kind: OutputKind::Anthropic,
        new_text: "new".to_string(),
    };
    assert!(rewrite_tool_outputs(anthropic_bad, &[anthropic_patch]).is_none());
    assert_eq!(
        rewrite_tool_outputs(original, &[]).unwrap(),
        original.to_vec()
    );
}

#[test]
fn unchanged_tool_outputs_return_original_request_bytes() {
    let p = new_test_proxy("https://example.com");
    let args_token = serde_json::to_string(r#"{"cmd":"echo hi"}"#).unwrap();
    let out_token = serde_json::to_string("hi\n").unwrap();
    let responses_body = [
        "{\n  \"stream\": false,\n  \"model\": \"gpt-5.4\",\n  \"input\": [\n",
        "    {\"type\": \"function_call\", \"name\": \"exec_command\", \"call_id\": \"call_1\", \"arguments\": ",
        args_token.as_str(),
        "},\n    {\"type\": \"function_call_output\", \"call_id\": \"call_1\", \"output\": ",
        out_token.as_str(),
        "}\n  ]\n}\n",
    ]
    .concat()
    .into_bytes();
    let (out, entry) =
        p.process_request(&responses_body, "POST", "/v1/responses", "application/json");
    assert_eq!(out, responses_body);
    assert_eq!(entry.unwrap().tool_results[0].compactor, "passthrough");

    let anthropic_body = [
        "{\n  \"temperature\": 0.2,\n  \"model\": \"claude-opus-4-5\",\n  \"messages\": [\n",
        "    {\"role\": \"assistant\", \"content\": [{\"type\": \"tool_use\", \"id\": \"tu_n\", \"name\": \"Bash\", \"input\": {\"command\": \"echo hi\"}}]},\n",
        "    {\"role\": \"user\", \"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"tu_n\", \"content\": ",
        out_token.as_str(),
        "}]}\n  ]\n}\n",
    ]
    .concat()
    .into_bytes();
    let (out, entry) =
        p.process_request(&anthropic_body, "POST", "/v1/messages", "application/json");
    assert_eq!(out, anthropic_body);
    assert_eq!(entry.unwrap().tool_results[0].compactor, "passthrough");
}

#[tokio::test]
async fn oversized_request_body_returns_400_without_forwarding() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .fallback(counted_echo)
        .with_state(hits.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let p = new_test_proxy(&format!("http://{}", addr));
    let big_body = vec![b'a'; 32 * 1024 * 1024 + 1];
    let req = AxumRequest::builder()
        .method("POST")
        .uri("/v1/messages")
        .header("content-type", "application/json")
        .header("x-api-key", "sk-ant-test")
        .body(Body::from(big_body))
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(
        text.contains("failed to read request body"),
        "response {}",
        text
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[test]
fn level_four_unresolved_code_mode_output_stays_raw() {
    let p = new_test_proxy_at_level("https://example.com", 4);
    let raw = messy_passthrough_output();
    let cases = [
        concat!(
            "const a = await tools.exec_command({\"cmd\":\"git status\"});\n",
            "const b = await tools.exec_command({\"cmd\":\"mvn test\"});"
        ),
        concat!(
            "const a = tools.mcp__opsmaxx__execute_command({\"command\":\"systemctl status app\"});\n",
            "const b = tools.mcp__opsmaxx__execute_command({\"command\":\"mvn test\"});\n",
            "await Promise.all([a, b]);"
        ),
        "const x = 1;",
    ];
    for js in cases {
        let (body, entry) = code_mode_request(&p, js, &raw);
        let entry = entry.expect("entry");
        assert_eq!(entry.level, 4);
        assert_eq!(entry.tool_results.len(), 1, "js {}", js);
        assert_eq!(entry.tool_results[0].compactor, "passthrough", "js {}", js);
        assert_eq!(responses_output_text(&body), raw, "js {}", js);
    }
}

#[test]
fn direct_exec_command_with_command_field_compacts() {
    let p = new_test_proxy("https://example.com");
    let raw_status = git_status_output();
    let expected = compact_expected(&p, "Bash", json!({"command": "git status"}), &raw_status);
    let body = build_responses_request_body(
        "call_cmd",
        "function_call",
        "exec_command",
        r#"{"command":"git status"}"#,
        &raw_status,
    );
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].tool_name, "Bash");
    assert_eq!(entry.tool_results[0].compactor, "git_status");
    let out: Value = serde_json::from_slice(&new_body).unwrap();
    assert_eq!(out["input"][1]["output"], expected);
}

#[test]
fn level_three_and_four_special_tools_stay_raw() {
    let raw = messy_passthrough_output();
    let tools = [
        ("apply_patch", json!({"patch": "*** Begin Patch"})),
        ("web_search", json!({"query": "rust"})),
        ("mcp__memory__search", json!({"query": "deploy"})),
    ];
    for level in [3, 4] {
        let p = new_test_proxy_at_level("https://example.com", level);
        for (name, args) in &tools {
            let (body, entry) = responses_request(
                &p,
                json!({
                    "model": "gpt-5.4",
                    "input": [
                        {"type": "function_call", "call_id": "call_special", "name": name, "arguments": args.to_string()},
                        {"type": "function_call_output", "call_id": "call_special", "output": raw}
                    ]
                }),
            );
            let entry = entry.expect("entry");
            assert_eq!(entry.level as i64, level, "tool {}", name);
            assert_eq!(entry.tool_results.len(), 1, "tool {}", name);
            assert_eq!(
                entry.tool_results[0].compactor, "passthrough",
                "level {} tool {}",
                level, name
            );
            assert_eq!(
                responses_output_text(&body),
                raw,
                "level {} tool {}",
                level,
                name
            );
        }

        let builtin_body = json!({
            "model": "gpt-5.4",
            "input": [
                {"type": "web_search_call", "id": "ws_1", "status": "completed"},
                {"type": "web_search_call_output", "id": "ws_1", "output": raw}
            ]
        });
        let expected_bytes = serde_json::to_vec(&builtin_body).unwrap();
        let (body, entry) = responses_request(&p, builtin_body);
        assert_eq!(body, expected_bytes, "level {}", level);
        assert!(entry.unwrap().tool_results.is_empty(), "level {}", level);
    }
}

fn long_json_array_output() -> String {
    let mut s = String::from("[\n");
    for i in 0..180 {
        if i > 0 {
            s.push_str(",\n");
        }
        s.push_str(&format!(
            "  {{\"id\":{i},\"name\":\"item-{i:04}\",\"n\":1e2}}"
        ));
    }
    s.push_str("\n]\n");
    s
}

#[test]
fn json_truncation_records_recall_id_without_hint_line() {
    let p = new_test_proxy_at_level("https://example.com", 4);
    let raw = long_json_array_output();
    assert!(raw.len() > 4000, "len {}", raw.len());
    let body = build_responses_request_body(
        "call_json_trunc",
        "function_call",
        "exec_command",
        r#"{"cmd":"python3 dump_payload.py"}"#,
        &raw,
    );
    let (out, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "json");
    assert!(!tr.recall_id.is_empty());
    assert_eq!(crate::recall::load(&tr.recall_id).unwrap(), raw);
    let compacted = responses_output_text(&out);
    assert!(
        compacted.contains("... omitted ") && compacted.contains(" items ..."),
        "{}",
        compacted
    );
    assert!(!compacted.contains("[token-saver recall:"), "{}", compacted);
    serde_json::from_str::<Value>(compacted.trim()).unwrap();
}

fn truncated_json_object_40215() -> String {
    let mut raw = String::from("{\"rows\":[");
    while raw.len() < 40215 {
        raw.push_str("\"k\":\"vvvvvvvvvv\",");
    }
    raw.truncate(40215);
    raw
}

#[test]
fn truncated_json_fallback_records_recall_id_and_omission_marker() {
    let p = new_test_proxy_at_level("https://example.com", 4);
    let raw = truncated_json_object_40215();
    assert!(serde_json::from_str::<Value>(raw.trim()).is_err());
    let body = build_responses_request_body(
        "call_invalid_json",
        "function_call",
        "exec_command",
        r#"{"cmd":"python3 dump_payload.py --output json"}"#,
        &raw,
    );
    let (out, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "truncate");
    assert!(tr.passthrough_reason.is_empty());
    assert!(!tr.recall_id.is_empty());
    assert_eq!(crate::recall::load(&tr.recall_id).unwrap(), raw);
    let compacted = responses_output_text(&out);
    assert!(
        compacted.contains("... omitted ") && compacted.contains(" chars ..."),
        "{}",
        compacted
    );
    assert!(compacted.len() <= raw.len());
}

#[test]
fn passthrough_jsonl_records_reason_and_error_fallback_does_not() {
    let p = new_test_proxy("https://example.com");
    let body = build_responses_request_body(
        "call_cat",
        "function_call",
        "exec_command",
        r#"{"cmd":"cat README.md"}"#,
        "hello\n",
    );
    let (_, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "passthrough");
    assert_eq!(tr.passthrough_reason, "protected_file_body");
    let json = serde_json::to_value(tr).unwrap();
    assert_eq!(json["passthrough_reason"], "protected_file_body");

    let fail = new_test_proxy("https://example.com");
    let raw = git_status_output();
    let body = build_responses_request_body(
        "call_error_reason",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &raw,
    );
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let blocked = dir.join("blocked-as-archive-dir");
    std::fs::write(&blocked, "not a directory").unwrap();
    let previous = crate::recall::set_test_dir(Some(blocked));
    let (_, entry) = fail.process_request(&body, "POST", "/v1/responses", "application/json");
    crate::recall::set_test_dir(previous);
    let entry = entry.expect("entry");
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "recall_failed");
    assert!(tr.passthrough_reason.is_empty());
    assert!(serde_json::to_value(tr)
        .unwrap()
        .get("passthrough_reason")
        .is_none());
}

#[test]
fn same_cwd_requests_with_different_first_user_messages_get_different_session_keys() {
    let make = |user: &str| {
        json!({
            "cwd": "/repo",
            "model": "gpt-5.4",
            "input": [
                {"role": "user", "content": user},
                {"type": "function_call", "call_id": "call_sess", "name": "exec_command", "arguments": "{\"cmd\":\"git status\"}"},
                {"type": "function_call_output", "call_id": "call_sess", "output": git_status_output()}
            ]
        })
    };
    let a = make("first task about cache");
    let b = make("second task about json");
    let key_a = cache_session_key(&a, "/repo");
    let key_b = cache_session_key(&b, "/repo");
    assert_ne!(key_a, key_b);
    assert!(key_a.starts_with("cwd:/repo#"), "{}", key_a);
    assert!(key_b.starts_with("cwd:/repo#"), "{}", key_b);

    let p = new_test_proxy("https://example.com");
    let (_, entry_a) = responses_request(&p, a);
    let (_, entry_b) = responses_request(&p, b);
    assert_eq!(entry_a.expect("a").session_key, key_a);
    assert_eq!(entry_b.expect("b").session_key, key_b);
}

#[test]
fn rewritten_request_records_cache_guard_fields() {
    let p = new_test_proxy("https://example.com");
    let raw = git_status_output();
    let body = build_responses_request_body(
        "call_rewritten",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &raw,
    );
    let (out, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    assert_ne!(out, body);
    let entry = entry.expect("entry");
    assert!(entry.rewritten);
    assert!(entry.rewrite_saved_chars > 0);
    assert!(entry.history_frozen);
    assert!(!entry.below_threshold);
    assert!(!entry.cache_bypassed);
    let json = serde_json::to_value(&entry).unwrap();
    assert_eq!(json["rewritten"], true);
    assert!(json["rewrite_saved_chars"].as_u64().unwrap() > 0);
    assert_eq!(json["history_frozen"], true);
}

#[test]
fn below_threshold_keeps_original_request_bytes() {
    let p = new_test_proxy("https://example.com");
    let raw = "{ \"n\": 1 }\n";
    let body = build_responses_request_body(
        "call_below",
        "function_call",
        "exec_command",
        r#"{"cmd":"python3 dump_payload.py"}"#,
        raw,
    );
    let compacted = compact_expected(
        &p,
        "Bash",
        json!({"command": "python3 dump_payload.py"}),
        raw,
    );
    assert!(compacted.len() < raw.len());
    assert!(raw.len() - compacted.len() < 16);
    let (out, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    assert_eq!(out, body);
    let entry = entry.expect("entry");
    assert!(entry.below_threshold);
    assert!(entry.history_frozen);
    assert!(!entry.rewritten);
    assert_eq!(entry.tool_results[0].compactor, "below_threshold");
    let json = serde_json::to_value(&entry).unwrap();
    assert_eq!(json["below_threshold"], true);
    assert_eq!(json["history_frozen"], true);
}

#[test]
fn cache_bypassed_request_records_guard_fields() {
    use super::cache_usage::CacheUsage;
    let p = new_test_proxy("https://example.com");
    let body = build_responses_request_body(
        "call_bypass_fields",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        &git_status_output(),
    );
    let now = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    {
        let mut guard = p.cache_guard.lock().unwrap();
        guard.observe(
            "default",
            CacheUsage {
                prompt_tokens: 5000,
                cached_tokens: 4000,
            },
            true,
            now,
        );
        guard.observe(
            "default",
            CacheUsage {
                prompt_tokens: 5000,
                cached_tokens: 0,
            },
            true,
            now + 1,
        );
        guard.observe(
            "default",
            CacheUsage {
                prompt_tokens: 5000,
                cached_tokens: 0,
            },
            true,
            now + 2,
        );
    }
    let (out, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    assert_eq!(out, body);
    let entry = entry.expect("entry");
    assert!(entry.cache_bypassed);
    assert!(entry.history_frozen);
    assert!(entry.tool_results.is_empty());
    let json = serde_json::to_value(&entry).unwrap();
    assert_eq!(json["cache_bypassed"], true);
    assert_eq!(json["history_frozen"], true);
}

#[test]
fn char_truncation_omission_marker_adds_recall_hint() {
    let p = new_test_proxy_at_level("https://example.com", 4);
    let raw = format!("{}\n", "x".repeat(4500));
    let body = build_responses_request_body(
        "call_char_trunc",
        "function_call",
        "exec_command",
        r#"{"cmd":"echo longline"}"#,
        &raw,
    );
    let (out, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "truncate");
    assert!(!tr.recall_id.is_empty());
    let compacted = responses_output_text(&out);
    assert!(
        compacted.contains("... omitted ") && compacted.contains(" chars ..."),
        "{}",
        compacted
    );
    assert!(
        compacted.contains("[token-saver recall: tks recall "),
        "{}",
        compacted
    );
    assert!(compacted.contains(&tr.recall_id), "{}", compacted);
}
