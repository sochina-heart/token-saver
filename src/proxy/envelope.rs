const CODEX_OUTPUT_MARKER: &str = "\nOutput:\n";

/// splitCodexEnvelope separates the Codex exec_command wrapper from the real
/// stdout. If the envelope isn't there, body == raw and ok == false.
pub fn split_codex_envelope(raw: &str) -> (String, String, bool) {
    if !raw.starts_with("Chunk ID: ") {
        return (String::new(), raw.to_string(), false);
    }
    let idx = match raw.find(CODEX_OUTPUT_MARKER) {
        Some(i) => i,
        None => return (String::new(), raw.to_string(), false),
    };
    let split = idx + CODEX_OUTPUT_MARKER.len();
    let mut header = raw[..split].to_string();
    let mut body = &raw[split..];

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
