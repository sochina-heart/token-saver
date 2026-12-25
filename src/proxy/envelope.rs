const CODEX_OUTPUT_MARKER: &str = "\nOutput:\n";
const CODE_MODE_PREFIX: &str = "Script completed\n";

/// splitCodexEnvelope separates the Codex exec_command wrapper from the real
/// stdout. If the envelope isn't there, body == raw and ok == false.
pub fn split_codex_envelope(raw: &str) -> (String, String, bool) {
    if raw.starts_with("Chunk ID: ") {
        return split_after_marker(raw);
    }
    if raw.starts_with(CODE_MODE_PREFIX) {
        return split_after_marker(raw);
    }
    (String::new(), raw.to_string(), false)
}

fn split_after_marker(raw: &str) -> (String, String, bool) {
    let idx = match raw.find(CODEX_OUTPUT_MARKER) {
        Some(i) => i,
        None => return (String::new(), raw.to_string(), false),
    };
    let split = idx + CODEX_OUTPUT_MARKER.len();
    let mut header = raw[..split].to_string();
    let mut body = &raw[split..];

    if body.starts_with('\n') {
        header.push('\n');
        body = &body[1..];
    }

    if body.starts_with("Total output lines: ") {
        if let Some(nl) = body.find('\n') {
            let mut total_line = body[..nl + 1].to_string();
            let mut rest = &body[nl + 1..];
            if rest.starts_with('\n') {
                total_line.push('\n');
                rest = &rest[1..];
            }
            header.push_str(&total_line);
            body = rest;
        }
    }
    (header, body.to_string(), true)
}

/// Compact the shell log inside an MCP remote-shell payload.
/// JSON wrappers stay JSON; unparseable payloads fall back to stdout splitting.
pub fn compact_mcp_shell_payload(
    raw: &str,
    mut compact_body: impl FnMut(&str) -> String,
) -> String {
    let trimmed = raw.trim();
    if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if compact_mcp_json_value(&mut v, &mut compact_body) {
            if let Ok(out) = serde_json::to_string(&v) {
                if out.len() <= raw.len() {
                    return out;
                }
            }
        }
        return raw.to_string();
    }
    if let Some((head, body, tail)) = split_stdout_stderr(raw) {
        let compacted = compact_body(&body);
        let out = format!("{}{}{}", head, compacted, tail);
        if out.len() <= raw.len() {
            return out;
        }
    }
    compact_body(raw)
}

fn compact_mcp_json_value(
    v: &mut serde_json::Value,
    compact_body: &mut impl FnMut(&str) -> String,
) -> bool {
    let Some(arr) = v.get_mut("content").and_then(|c| c.as_array_mut()) else {
        return false;
    };
    let mut changed = false;
    for item in arr {
        let Some(text) = item
            .get("text")
            .and_then(|t| t.as_str())
            .map(|s| s.to_string())
        else {
            continue;
        };
        let next = if let Some((head, body, tail)) = split_stdout_stderr(&text) {
            format!("{}{}{}", head, compact_body(&body), tail)
        } else {
            compact_body(&text)
        };
        if next != text && next.len() <= text.len() {
            item["text"] = serde_json::Value::String(next);
            changed = true;
        }
    }
    changed
}

fn split_stdout_stderr(text: &str) -> Option<(String, String, String)> {
    let marker = "stdout:\n";
    let idx = text.find(marker)?;
    let head = text[..idx + marker.len()].to_string();
    let rest = &text[idx + marker.len()..];
    if let Some(stderr_idx) = rest.find("\nstderr:\n") {
        let body = rest[..stderr_idx].to_string();
        let tail = rest[stderr_idx..].to_string();
        Some((head, body, tail))
    } else {
        Some((head, rest.to_string(), String::new()))
    }
}
