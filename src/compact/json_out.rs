use super::level::CompressionLevel;
use serde_json::Value;

/// Validate JSON and drop insignificant whitespace without rewriting tokens.
pub fn minify_json(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    serde_json::from_str::<Value>(trimmed).ok()?;
    let mut out = String::with_capacity(trimmed.len());
    let mut in_string = false;
    let mut escaped = false;
    for c in trimmed.chars() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
            continue;
        }
        if c.is_whitespace() {
            continue;
        }
        out.push(c);
    }
    if in_string || escaped {
        return None;
    }
    if raw.ends_with('\n') && !out.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

/// Keep a JSON array parseable by omitting middle items instead of slicing bytes.
pub fn truncate_json_array(minified: &str, level: CompressionLevel) -> Option<String> {
    let trimmed = minified.trim();
    if !trimmed.starts_with('[') || trimmed.len() <= level.unmatched_min_chars() {
        return None;
    }
    let items = split_json_array_items(trimmed)?;
    if items.len() < 3 {
        return None;
    }
    let head_budget = level.unmatched_head_chars();
    let tail_budget = level.unmatched_tail_chars();
    let mut head_end = 0usize;
    let mut head_chars = 0usize;
    while head_end < items.len() {
        let next = items[head_end].len();
        if head_end > 0 && head_chars + next > head_budget {
            break;
        }
        head_chars += next;
        head_end += 1;
    }
    let mut tail_start = items.len();
    let mut tail_chars = 0usize;
    while tail_start > head_end {
        let next = items[tail_start - 1].len();
        if tail_start < items.len() && tail_chars + next > tail_budget {
            break;
        }
        tail_chars += next;
        tail_start -= 1;
    }
    if tail_start <= head_end {
        return None;
    }
    let omitted = tail_start - head_end;
    if omitted == 0 {
        return None;
    }
    let mut out = String::from("[");
    for (i, item) in items[..head_end].iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(item);
    }
    if head_end > 0 {
        out.push(',');
    }
    out.push_str(&format!("\"... omitted {} items ...\"", omitted));
    for item in &items[tail_start..] {
        out.push(',');
        out.push_str(item);
    }
    out.push(']');
    if minified.ends_with('\n') {
        out.push('\n');
    }
    if out.len() >= minified.len() {
        return None;
    }
    serde_json::from_str::<Value>(out.trim()).ok()?;
    Some(out)
}

pub fn looks_like_json_text(raw: &str) -> bool {
    let trimmed = raw.trim_start();
    trimmed.starts_with('{') || trimmed.starts_with('[')
}

fn split_json_array_items(raw: &str) -> Option<Vec<&str>> {
    let bytes = raw.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut items = Vec::new();
    let mut i = 1usize;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut start = 1usize;
    while i < bytes.len() {
        let c = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' => in_string = true,
            b'[' | b'{' => depth += 1,
            b']' if depth == 0 => {
                let item = raw[start..i].trim();
                if !item.is_empty() {
                    items.push(item);
                }
                return Some(items);
            }
            b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                let item = raw[start..i].trim();
                if item.is_empty() {
                    return None;
                }
                items.push(item);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}
