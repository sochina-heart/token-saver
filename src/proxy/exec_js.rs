/// Extract a single shell command from Codex code-mode `exec` JavaScript.
///
/// Returns `None` when the script runs multiple tools, mixes in non-shell
/// tools, or the command string cannot be recovered.
pub fn extract_exec_command(js: &str) -> Option<ExtractedCommand> {
    let calls = find_tool_calls(js);
    if calls.is_empty() {
        return None;
    }
    if calls.len() != 1 {
        return None;
    }
    let call = &calls[0];
    if call.name == "exec_command" {
        let cmd = extract_cmd_from_arg(&call.arg, &["cmd", "command"])?;
        if cmd.trim().is_empty() {
            return None;
        }
        return Some(ExtractedCommand {
            command: cmd,
            mcp_shell: false,
        });
    }
    if is_mcp_remote_shell(&call.name) {
        let cmd = extract_cmd_from_arg(&call.arg, &["command", "cmd"])?;
        if cmd.trim().is_empty() {
            return None;
        }
        return Some(ExtractedCommand {
            command: cmd,
            mcp_shell: true,
        });
    }
    None
}

pub fn is_mcp_remote_shell(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with("execute_command") || lower.ends_with("__execute_command")
}

pub fn extract_mcp_command(arguments: &str, input_text: &str) -> Option<String> {
    for raw in [arguments, input_text] {
        if raw.trim().is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) {
            for key in ["command", "cmd"] {
                if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
                    if !s.trim().is_empty() {
                        return Some(s.to_string());
                    }
                }
            }
        }
        if let Some(s) = extract_js_object_string(raw, &["command", "cmd"]) {
            if !s.trim().is_empty() {
                return Some(s);
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedCommand {
    pub command: String,
    pub mcp_shell: bool,
}

struct ToolCall {
    name: String,
    arg: String,
}

fn find_tool_calls(js: &str) -> Vec<ToolCall> {
    let chars: Vec<char> = js.chars().collect();
    let mut calls = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if starts_with_at(&chars, i, "tools.") && !in_string_or_comment(&chars, i) {
            let name_start = i + 6;
            let mut j = name_start;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > name_start && j < chars.len() && chars[j] == '(' {
                let name: String = chars[name_start..j].iter().collect();
                if let Some((arg, end)) = read_call_arg(&chars, j) {
                    calls.push(ToolCall { name, arg });
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    calls
}

fn starts_with_at(chars: &[char], i: usize, pat: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    i + p.len() <= chars.len() && chars[i..i + p.len()] == p[..]
}

fn in_string_or_comment(chars: &[char], idx: usize) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    let mut in_template = false;
    let mut escaped = false;
    let mut i = 0;
    while i < idx {
        let r = chars[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if r == '\\' && (in_single || in_double || in_template) {
            escaped = true;
            i += 1;
            continue;
        }
        if !in_single && !in_double && !in_template {
            if r == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
                while i < idx && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            if r == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
                continue;
            }
        }
        if r == '\'' && !in_double && !in_template {
            in_single = !in_single;
        } else if r == '"' && !in_single && !in_template {
            in_double = !in_double;
        } else if r == '`' && !in_single && !in_double {
            in_template = !in_template;
        }
        i += 1;
    }
    in_single || in_double || in_template
}

fn read_call_arg(chars: &[char], open_paren: usize) -> Option<(String, usize)> {
    let mut i = open_paren + 1;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() {
        return None;
    }
    let start = i;
    let mut depth_paren = 1;
    let mut depth_brace = 0;
    let mut depth_brack = 0;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_template = false;
    let mut escaped = false;
    while i < chars.len() {
        let r = chars[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if r == '\\' && (in_single || in_double || in_template) {
            escaped = true;
            i += 1;
            continue;
        }
        if r == '\'' && !in_double && !in_template {
            in_single = !in_single;
        } else if r == '"' && !in_single && !in_template {
            in_double = !in_double;
        } else if r == '`' && !in_single && !in_double {
            in_template = !in_template;
        } else if !in_single && !in_double && !in_template {
            match r {
                '(' => depth_paren += 1,
                ')' => {
                    depth_paren -= 1;
                    if depth_paren == 0 && depth_brace == 0 && depth_brack == 0 {
                        let arg: String = chars[start..i].iter().collect();
                        return Some((arg.trim().to_string(), i + 1));
                    }
                }
                '{' => depth_brace += 1,
                '}' => depth_brace -= 1,
                '[' => depth_brack += 1,
                ']' => depth_brack -= 1,
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn extract_cmd_from_arg(arg: &str, keys: &[&str]) -> Option<String> {
    let arg = arg.trim();
    if arg.is_empty() {
        return None;
    }
    if let Some(s) = parse_js_string(arg) {
        return Some(s);
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(arg) {
        for key in keys {
            if let Some(s) = v.get(*key).and_then(|x| x.as_str()) {
                return Some(s.to_string());
            }
        }
    }
    extract_js_object_string(arg, keys)
}

fn extract_js_object_string(arg: &str, keys: &[&str]) -> Option<String> {
    let chars: Vec<char> = arg.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() || chars[i] == '{' || chars[i] == ',' {
            i += 1;
            continue;
        }
        let (key, next) = read_object_key(&chars, i)?;
        i = next;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != ':' {
            return None;
        }
        i += 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if keys.iter().any(|k| *k == key) {
            let rest: String = chars[i..].iter().collect();
            return parse_js_string(rest.trim());
        }
        i = skip_js_value(&chars, i)?;
    }
    None
}

fn read_object_key(chars: &[char], i: usize) -> Option<(String, usize)> {
    if i >= chars.len() {
        return None;
    }
    if chars[i] == '"' || chars[i] == '\'' {
        let s = parse_js_string(&chars[i..].iter().collect::<String>())?;
        let quote = chars[i];
        let mut j = i + 1;
        let mut escaped = false;
        while j < chars.len() {
            if escaped {
                escaped = false;
                j += 1;
                continue;
            }
            if chars[j] == '\\' {
                escaped = true;
                j += 1;
                continue;
            }
            if chars[j] == quote {
                return Some((s, j + 1));
            }
            j += 1;
        }
        return None;
    }
    if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
        let mut j = i + 1;
        while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
            j += 1;
        }
        return Some((chars[i..j].iter().collect(), j));
    }
    None
}

fn skip_js_value(chars: &[char], mut i: usize) -> Option<usize> {
    if i >= chars.len() {
        return None;
    }
    if chars[i] == '"' || chars[i] == '\'' || chars[i] == '`' {
        let quote = chars[i];
        i += 1;
        let mut escaped = false;
        while i < chars.len() {
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            if chars[i] == '\\' {
                escaped = true;
                i += 1;
                continue;
            }
            if chars[i] == quote {
                return Some(i + 1);
            }
            i += 1;
        }
        return None;
    }
    let mut depth = 0;
    while i < chars.len() {
        match chars[i] {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
            ',' if depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    Some(i)
}

fn parse_js_string(s: &str) -> Option<String> {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let quote = chars[0];
    if quote != '"' && quote != '\'' && quote != '`' {
        return None;
    }
    let mut out = String::new();
    let mut i = 1;
    let mut escaped = false;
    while i < chars.len() {
        let r = chars[i];
        if escaped {
            out.push(match r {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            });
            escaped = false;
            i += 1;
            continue;
        }
        if r == '\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if r == quote {
            return Some(out);
        }
        out.push(r);
        i += 1;
    }
    None
}
