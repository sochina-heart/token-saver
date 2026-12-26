use serde_json::Value;

/// Best-effort project directory from a Codex/Responses request.
pub fn request_cwd(req: &Value) -> String {
    if let Some(cwd) = req.get("cwd").and_then(Value::as_str) {
        let cwd = cwd.trim();
        if !cwd.is_empty() {
            return cwd.to_string();
        }
    }
    find_cwd(req).unwrap_or_default()
}

fn find_cwd(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => cwd_from_text(s),
        Value::Array(items) => items.iter().find_map(find_cwd),
        Value::Object(map) => {
            if let Some(cwd) = map.get("cwd").and_then(Value::as_str) {
                let cwd = cwd.trim();
                if !cwd.is_empty() {
                    return Some(cwd.to_string());
                }
            }
            if let Some(cwd) = map.get("workdir").and_then(Value::as_str) {
                let cwd = cwd.trim();
                if !cwd.is_empty() {
                    return Some(cwd.to_string());
                }
            }
            map.values().find_map(find_cwd)
        }
        _ => None,
    }
}

fn cwd_from_text(text: &str) -> Option<String> {
    let start = text.find("<cwd>")?;
    let rest = &text[start + 5..];
    let end = rest.find("</cwd>")?;
    let cwd = rest[..end].trim();
    if cwd.is_empty() {
        None
    } else {
        Some(cwd.to_string())
    }
}

/// turnIndex counts how many assistant-side turns are already present in
/// the request.
pub fn turn_index(req: &Value) -> i64 {
    if let Some(msgs) = req.get("messages").and_then(Value::as_array) {
        let mut n = 0i64;
        for m in msgs {
            if let Some(mm) = m.as_object() {
                if mm.get("role").and_then(Value::as_str) == Some("assistant") {
                    n += 1;
                }
            }
        }
        return n;
    }

    if let Some(input) = req.get("input").and_then(Value::as_array) {
        let mut n = 0i64;
        for item in input {
            if let Some(b) = item.as_object() {
                let typ = b.get("type").and_then(Value::as_str).unwrap_or("");
                if typ == "function_call" || typ == "custom_tool_call" {
                    n += 1;
                }
            }
        }
        return n;
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_cwd_prefers_top_level_and_trims() {
        assert_eq!(
            request_cwd(&json!({
                "cwd": "  /repo  ",
                "input": [{"cwd": "/nested"}]
            })),
            "/repo"
        );
        assert_eq!(
            request_cwd(&json!({
                "cwd": "   ",
                "input": [{"cwd": " /nested "}]
            })),
            "/nested"
        );
    }

    #[test]
    fn request_cwd_finds_nested_fields_tags_and_workdir() {
        assert_eq!(
            request_cwd(&json!({"input": [{"workdir": " /wd "}]})),
            "/wd"
        );
        assert_eq!(
            request_cwd(&json!({
                "input": [{"type": "message", "content": [
                    {"type": "input_text", "text": "pre <cwd> /tag/dir </cwd> post"}
                ]}]
            })),
            "/tag/dir"
        );
        assert_eq!(
            request_cwd(&json!({
                "cwd": 123,
                "input": [{"workdir": "/after-nonstring"}]
            })),
            "/after-nonstring"
        );
        assert_eq!(
            request_cwd(&json!({
                "input": [{"cwd": "   "}, {"workdir": "/second"}]
            })),
            "/second"
        );
    }

    #[test]
    fn request_cwd_ignores_empty_or_unclosed_tags() {
        assert_eq!(request_cwd(&json!({})), "");
        assert_eq!(
            request_cwd(&json!({"input": ["plain", "<cwd>   </cwd>"]})),
            ""
        );
        assert_eq!(request_cwd(&json!({"input": ["<cwd>/unclosed"]})), "");
    }
}
