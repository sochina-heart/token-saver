use serde_json::Value;

/// Prompt-cache accounting extracted from an upstream response usage block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheUsage {
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
}

impl CacheUsage {
    pub fn merge(&mut self, other: CacheUsage) {
        self.prompt_tokens = self.prompt_tokens.max(other.prompt_tokens);
        self.cached_tokens = self.cached_tokens.max(other.cached_tokens);
    }

    pub fn hit_pct(&self) -> i64 {
        if self.prompt_tokens == 0 {
            return 0;
        }
        ((self.cached_tokens as u128 * 100) / self.prompt_tokens as u128) as i64
    }
}

/// Extract normalized prompt/cache token counts from a usage object.
///
/// OpenAI/Codex usage reports total input tokens with cached tokens in a
/// details object. Anthropic reports uncached input, cache reads and cache
/// creation as separate fields, so its total prompt size is their sum.
pub fn extract_usage(value: &Value) -> Option<CacheUsage> {
    let usage = value
        .get("usage")
        .filter(|u| u.is_object())
        .or_else(|| value.get("response").and_then(|r| r.get("usage")))
        .or_else(|| value.get("message").and_then(|m| m.get("usage")))?;
    let obj = usage.as_object()?;
    let num = |key: &str| obj.get(key).and_then(Value::as_u64);

    let cache_read = num("cache_read_input_tokens");
    let cache_creation = num("cache_creation_input_tokens");
    if cache_read.is_some() || cache_creation.is_some() {
        let base = num("input_tokens").unwrap_or(0);
        let read = cache_read.unwrap_or(0);
        let created = cache_creation.unwrap_or(0);
        let total = base.saturating_add(read).saturating_add(created);
        if total == 0 {
            return None;
        }
        return Some(CacheUsage {
            prompt_tokens: total,
            cached_tokens: read,
        });
    }

    let total = num("input_tokens").or_else(|| num("prompt_tokens"))?;
    let cached = obj
        .get("input_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| {
            obj.get("prompt_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .and_then(Value::as_u64)
        })
        .or_else(|| num("cached_tokens"))
        .unwrap_or(0);
    if total == 0 {
        return None;
    }
    Some(CacheUsage {
        prompt_tokens: total,
        cached_tokens: cached,
    })
}

const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Incrementally reads usage from either a JSON response body or an SSE
/// stream, keeping the response bytes themselves untouched.
pub struct UsageTap {
    sse: bool,
    line_buf: Vec<u8>,
    body: Vec<u8>,
    pub usage: CacheUsage,
}

impl UsageTap {
    pub fn new(sse: bool) -> Self {
        Self {
            sse,
            line_buf: Vec::new(),
            body: Vec::new(),
            usage: CacheUsage::default(),
        }
    }

    pub fn feed(&mut self, chunk: &[u8]) {
        if self.sse {
            self.line_buf.extend_from_slice(chunk);
            while let Some(pos) = self.line_buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.line_buf.drain(..=pos).collect();
                self.process_sse_line(&line);
            }
            if self.line_buf.len() > MAX_BODY_BYTES {
                self.line_buf.clear();
            }
        } else if self.body.len() < MAX_BODY_BYTES {
            let room = MAX_BODY_BYTES - self.body.len();
            self.body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        }
    }

    pub fn finish(&mut self) {
        if self.sse {
            if !self.line_buf.is_empty() {
                let line = std::mem::take(&mut self.line_buf);
                self.process_sse_line(&line);
            }
        } else if let Ok(value) = serde_json::from_slice::<Value>(&self.body) {
            if let Some(usage) = extract_usage(&value) {
                self.usage.merge(usage);
            }
        }
    }

    fn process_sse_line(&mut self, line: &[u8]) {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(rest) = line.strip_prefix(b"data:") else {
            return;
        };
        let rest = rest.strip_prefix(b" ").unwrap_or(rest);
        if rest.is_empty() || rest == b"[DONE]" || !contains_usage_key(rest) {
            return;
        }
        if let Ok(value) = serde_json::from_slice::<Value>(rest) {
            if let Some(usage) = extract_usage(&value) {
                self.usage.merge(usage);
            }
        }
    }
}

fn contains_usage_key(bytes: &[u8]) -> bool {
    bytes.windows(b"\"usage\"".len()).any(|w| w == b"\"usage\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extract_openai_and_responses_usage() {
        let v = json!({"usage": {"input_tokens": 1000, "input_tokens_details": {"cached_tokens": 750}}});
        assert_eq!(
            extract_usage(&v),
            Some(CacheUsage {
                prompt_tokens: 1000,
                cached_tokens: 750
            })
        );
        let v = json!({"response": {"usage": {"prompt_tokens": 500, "prompt_tokens_details": {"cached_tokens": 100}}}});
        assert_eq!(
            extract_usage(&v),
            Some(CacheUsage {
                prompt_tokens: 500,
                cached_tokens: 100
            })
        );
        let v = json!({"usage": {"input_tokens": 42}});
        assert_eq!(
            extract_usage(&v),
            Some(CacheUsage {
                prompt_tokens: 42,
                cached_tokens: 0
            })
        );
        assert_eq!(extract_usage(&json!({"usage": {"output_tokens": 5}})), None);
        assert_eq!(extract_usage(&json!({"id": "x"})), None);
    }

    #[test]
    fn extract_anthropic_cache_usage() {
        let v = json!({"message": {"usage": {
            "input_tokens": 20,
            "cache_read_input_tokens": 800,
            "cache_creation_input_tokens": 180,
            "output_tokens": 10
        }}});
        assert_eq!(
            extract_usage(&v),
            Some(CacheUsage {
                prompt_tokens: 1000,
                cached_tokens: 800
            })
        );
        assert_eq!(
            CacheUsage {
                prompt_tokens: 1000,
                cached_tokens: 800
            }
            .hit_pct(),
            80
        );
        assert_eq!(CacheUsage::default().hit_pct(), 0);
    }

    #[test]
    fn tap_reads_json_body() {
        let mut tap = UsageTap::new(false);
        let body = br#"{"id":"r","usage":{"input_tokens":400,"input_tokens_details":{"cached_tokens":300}}}"#;
        tap.feed(&body[..10]);
        tap.feed(&body[10..]);
        tap.finish();
        assert_eq!(
            tap.usage,
            CacheUsage {
                prompt_tokens: 400,
                cached_tokens: 300
            }
        );
    }

    #[test]
    fn tap_reads_sse_lines_across_chunks() {
        let mut tap = UsageTap::new(true);
        let sse = [
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}\n\n",
            "event: response.completed\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":2000,\"input_tokens_details\":{\"cached_tokens\":1500}}}}\n\n",
        ]
        .concat();
        for chunk in sse.as_bytes().chunks(17) {
            tap.feed(chunk);
        }
        tap.finish();
        assert_eq!(
            tap.usage,
            CacheUsage {
                prompt_tokens: 2000,
                cached_tokens: 1500
            }
        );
    }

    #[test]
    fn tap_merges_anthropic_sse_events() {
        let mut tap = UsageTap::new(true);
        let sse = [
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":25,\"cache_read_input_tokens\":1000,\"cache_creation_input_tokens\":75,\"output_tokens\":1}}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":40}}\n\n",
        ]
        .concat();
        tap.feed(sse.as_bytes());
        tap.finish();
        assert_eq!(
            tap.usage,
            CacheUsage {
                prompt_tokens: 1100,
                cached_tokens: 1000
            }
        );
    }
}
