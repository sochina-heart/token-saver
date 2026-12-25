use serde_json::Value;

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
