use serde_json::Value;

/// Replace compacted tool outputs in the original request bytes.
/// Surrounding JSON stays byte-identical so prompt-cache prefixes survive.
pub fn rewrite_tool_outputs(original: &[u8], patches: &[OutputPatch]) -> Option<Vec<u8>> {
    if patches.is_empty() {
        return Some(original.to_vec());
    }
    let text = std::str::from_utf8(original).ok()?;
    let mut replacements = Vec::new();
    let mut applied = vec![false; patches.len()];
    collect_replacements(text, 0, patches, &mut replacements, &mut applied)?;
    if applied.iter().any(|done| !*done) {
        return None;
    }
    replacements.sort_by_key(|r| r.0);
    let mut out = Vec::with_capacity(original.len());
    let mut cursor = 0usize;
    for (start, end, bytes) in replacements {
        if start < cursor || end > original.len() || start > end {
            return None;
        }
        out.extend_from_slice(&original[cursor..start]);
        out.extend_from_slice(&bytes);
        cursor = end;
    }
    out.extend_from_slice(&original[cursor..]);
    Some(out)
}

#[derive(Debug, Clone)]
pub struct OutputPatch {
    pub id: String,
    pub kind: OutputKind,
    pub new_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    Responses,
    Anthropic,
}

fn collect_replacements(
    text: &str,
    mut i: usize,
    patches: &[OutputPatch],
    out: &mut Vec<(usize, usize, Vec<u8>)>,
    applied: &mut [bool],
) -> Option<usize> {
    i = skip_ws(text, i);
    let bytes = text.as_bytes();
    if i >= bytes.len() {
        return Some(i);
    }
    match bytes[i] {
        b'{' => collect_object(text, i, patches, out, applied),
        b'[' => collect_array(text, i, patches, out, applied),
        b'"' => {
            let (_, end) = parse_string(text, i)?;
            Some(end)
        }
        b't' | b'f' | b'n' | b'-' | b'0'..=b'9' => skip_literal(text, i),
        _ => None,
    }
}

fn collect_object(
    text: &str,
    start: usize,
    patches: &[OutputPatch],
    out: &mut Vec<(usize, usize, Vec<u8>)>,
    applied: &mut [bool],
) -> Option<usize> {
    let mut i = start + 1;
    let mut typ = None;
    let mut id = None;
    let mut output_span = None;
    let mut content_span = None;
    loop {
        i = skip_ws(text, i);
        let bytes = text.as_bytes();
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b'}' {
            maybe_patch_object(
                text,
                patches,
                out,
                applied,
                ObjectPatchInfo {
                    typ: typ.as_deref(),
                    id: id.as_deref(),
                    output_span,
                    content_span,
                },
            )?;
            return Some(i + 1);
        }
        if bytes[i] != b'"' {
            return None;
        }
        let (key, key_end) = parse_string(text, i)?;
        i = skip_ws(text, key_end);
        if i >= bytes.len() || bytes[i] != b':' {
            return None;
        }
        i = skip_ws(text, i + 1);
        let value_start = i;
        let value_end = collect_replacements(text, i, patches, out, applied)?;
        match key.as_str() {
            "type" => typ = string_value(text, value_start, value_end),
            "call_id" | "tool_use_id" => id = string_value(text, value_start, value_end),
            "output" => output_span = Some((value_start, value_end)),
            "content" => content_span = Some((value_start, value_end)),
            _ => {}
        }
        i = skip_ws(text, value_end);
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b',' {
            i += 1;
            continue;
        }
        if bytes[i] == b'}' {
            maybe_patch_object(
                text,
                patches,
                out,
                applied,
                ObjectPatchInfo {
                    typ: typ.as_deref(),
                    id: id.as_deref(),
                    output_span,
                    content_span,
                },
            )?;
            return Some(i + 1);
        }
        return None;
    }
}

fn collect_array(
    text: &str,
    start: usize,
    patches: &[OutputPatch],
    out: &mut Vec<(usize, usize, Vec<u8>)>,
    applied: &mut [bool],
) -> Option<usize> {
    let mut i = start + 1;
    loop {
        i = skip_ws(text, i);
        let bytes = text.as_bytes();
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b']' {
            return Some(i + 1);
        }
        i = collect_replacements(text, i, patches, out, applied)?;
        i = skip_ws(text, i);
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b',' {
            i += 1;
            continue;
        }
        if bytes[i] == b']' {
            return Some(i + 1);
        }
        return None;
    }
}

struct ObjectPatchInfo<'a> {
    typ: Option<&'a str>,
    id: Option<&'a str>,
    output_span: Option<(usize, usize)>,
    content_span: Option<(usize, usize)>,
}

fn maybe_patch_object(
    text: &str,
    patches: &[OutputPatch],
    out: &mut Vec<(usize, usize, Vec<u8>)>,
    applied: &mut [bool],
    info: ObjectPatchInfo<'_>,
) -> Option<()> {
    let Some(id) = info.id else {
        return Some(());
    };
    for (idx, patch) in patches.iter().enumerate() {
        if patch.id != id {
            continue;
        }
        match patch.kind {
            OutputKind::Responses
                if matches!(
                    info.typ,
                    Some("function_call_output" | "custom_tool_call_output")
                ) =>
            {
                if let Some((start, end)) = info.output_span {
                    push_output_replacements(text, start, end, patch, true, out)?;
                    applied[idx] = true;
                }
            }
            OutputKind::Anthropic if info.typ == Some("tool_result") => {
                if let Some((start, end)) = info.content_span {
                    push_output_replacements(text, start, end, patch, false, out)?;
                    applied[idx] = true;
                }
            }
            _ => {}
        }
    }
    Some(())
}

fn push_output_replacements(
    text: &str,
    start: usize,
    end: usize,
    patch: &OutputPatch,
    responses: bool,
    out: &mut Vec<(usize, usize, Vec<u8>)>,
) -> Option<()> {
    let raw = text.get(start..end)?.trim();
    if raw.starts_with('"') {
        out.push((
            start,
            end,
            serde_json::to_vec(&Value::String(patch.new_text.clone())).ok()?,
        ));
        return Some(());
    }
    if raw.starts_with('[') {
        let part_type = if responses { "input_text" } else { "text" };
        let spans = text_field_spans(text, start, end, part_type)?;
        if spans.is_empty() {
            return None;
        }
        for (i, (span_start, span_end)) in spans.into_iter().enumerate() {
            let value = if i == 0 { patch.new_text.as_str() } else { "" };
            out.push((
                span_start,
                span_end,
                serde_json::to_vec(&Value::String(value.to_string())).ok()?,
            ));
        }
        return Some(());
    }
    None
}

fn text_field_spans(
    text: &str,
    start: usize,
    end: usize,
    part_type: &str,
) -> Option<Vec<(usize, usize)>> {
    let bytes = text.as_bytes();
    if start >= end || bytes.get(start) != Some(&b'[') {
        return None;
    }
    let mut i = start + 1;
    let mut spans = Vec::new();
    loop {
        i = skip_ws(text, i);
        if i >= end {
            return None;
        }
        if bytes[i] == b']' {
            return Some(spans);
        }
        if bytes[i] == b'{' {
            if let Some(span) = object_text_span(text, i, part_type)? {
                spans.push(span);
            }
        }
        i = skip_value(text, i)?;
        i = skip_ws(text, i);
        if i >= end {
            return None;
        }
        if bytes[i] == b',' {
            i += 1;
            continue;
        }
        if bytes[i] == b']' {
            return Some(spans);
        }
        return None;
    }
}

fn object_text_span(text: &str, start: usize, part_type: &str) -> Option<Option<(usize, usize)>> {
    let mut i = start + 1;
    let mut typ = None;
    let mut text_span = None;
    loop {
        i = skip_ws(text, i);
        let bytes = text.as_bytes();
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b'}' {
            if typ.as_deref() == Some(part_type) {
                return Some(text_span);
            }
            return Some(None);
        }
        if bytes[i] != b'"' {
            return None;
        }
        let (key, key_end) = parse_string(text, i)?;
        i = skip_ws(text, key_end);
        if i >= bytes.len() || bytes[i] != b':' {
            return None;
        }
        i = skip_ws(text, i + 1);
        let value_start = i;
        let value_end = skip_value(text, i)?;
        match key.as_str() {
            "type" => typ = string_value(text, value_start, value_end),
            "text" => {
                let raw = text.get(value_start..value_end)?.trim();
                if raw.starts_with('"') {
                    text_span = Some((value_start, value_end));
                }
            }
            _ => {}
        }
        i = skip_ws(text, value_end);
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b',' {
            i += 1;
            continue;
        }
        if bytes[i] == b'}' {
            if typ.as_deref() == Some(part_type) {
                return Some(text_span);
            }
            return Some(None);
        }
        return None;
    }
}

fn skip_value(text: &str, i: usize) -> Option<usize> {
    collect_replacements(text, i, &[], &mut Vec::new(), &mut [])
}

fn string_value(text: &str, start: usize, end: usize) -> Option<String> {
    let raw = text.get(start..end)?.trim();
    serde_json::from_str::<String>(raw).ok()
}

fn parse_string(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if start >= bytes.len() || bytes[start] != b'"' {
        return None;
    }
    let mut i = start + 1;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if b == b'"' {
            let decoded = serde_json::from_str::<String>(&text[start..=i]).ok()?;
            return Some((decoded, i + 1));
        }
        i += 1;
    }
    None
}

fn skip_ws(text: &str, mut i: usize) -> usize {
    let bytes = text.as_bytes();
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\n' | b'\r' | b'\t') {
        i += 1;
    }
    i
}

fn skip_literal(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = start;
    while i < bytes.len()
        && !matches!(
            bytes[i],
            b' ' | b'\n' | b'\r' | b'\t' | b',' | b']' | b'}' | b':'
        )
    {
        i += 1;
    }
    if i == start {
        None
    } else {
        Some(i)
    }
}
