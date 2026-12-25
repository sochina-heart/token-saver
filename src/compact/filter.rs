use super::level::{keep_if_shorter, normalize_output};
use super::match_cmd::argv_has_flag;
use super::Context;

/// Shared log cleanup used by new command compactors.
pub fn prepare_log(raw: &str) -> String {
    normalize_output(raw)
}

pub fn finish(out: String, raw: &str) -> String {
    keep_if_shorter(out, raw)
}

pub fn is_error_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("error")
        || lower.contains("failed")
        || lower.contains("failure")
        || lower.contains("panic")
        || lower.contains("assertion")
        || lower.contains("exception")
        || line.contains("FAILED")
        || line.contains("[ERROR]")
}

pub fn is_warning_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("warning") || line.contains("[WARNING]") || line.starts_with("w: ")
}

pub fn looks_like_coord(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b':' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
            return true;
        }
        i += 1;
    }
    false
}

pub fn diagnostic_requested(argv: &[String]) -> bool {
    argv_has_flag(
        argv,
        &["-X", "--debug", "-vv", "-vvv", "--verbose", "--trace", "-x"],
    ) || argv.windows(2).any(|w| w[0] == "-v" && w[1] == "-v")
}

pub fn cap_lines(lines: &[String], max: usize, label: &str) -> Vec<String> {
    if lines.len() <= max {
        return lines.to_vec();
    }
    let mut out = lines[..max].to_vec();
    out.push(format!("... +{} more {}", lines.len() - max, label));
    out
}

pub fn join_lines(lines: &[String], raw: &str) -> String {
    let mut out = lines.join("\n");
    if !out.is_empty() && (raw.ends_with('\n') || !out.ends_with('\n')) {
        out.push('\n');
    }
    finish(out, raw)
}

pub fn group_diagnostics(raw: &str, ctx: &Context, per_file: usize, max_files: usize) -> String {
    let prepared = prepare_log(raw);
    let mut order: Vec<String> = Vec::new();
    let mut groups: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut other: Vec<String> = Vec::new();

    for line in prepared.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(file) = diagnostic_file(line) {
            if !groups.contains_key(&file) {
                order.push(file.clone());
            }
            groups.entry(file).or_default().push(line.to_string());
        } else if is_error_line(line) || is_warning_line(line) || looks_like_coord(line) {
            other.push(line.to_string());
        } else if is_summary_line(line) {
            other.push(line.to_string());
        }
    }

    if order.is_empty() && other.is_empty() {
        return raw.to_string();
    }

    let file_cap = ctx.limit(max_files);
    let per_file_cap = ctx.limit(per_file);
    let mut out: Vec<String> = Vec::new();
    for file in order.iter().take(file_cap) {
        let lines = groups.get(file).cloned().unwrap_or_default();
        out.extend(cap_lines(&lines, per_file_cap, "diagnostics"));
    }
    if order.len() > file_cap {
        out.push(format!("... +{} more files", order.len() - file_cap));
    }
    out.extend(other);
    join_lines(&out, raw)
}

fn diagnostic_file(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if let Some((file, rest)) = trimmed.split_once(':') {
        if rest
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false)
            && file.contains('.')
        {
            return Some(file.to_string());
        }
    }
    None
}

fn is_summary_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("found ")
        || lower.contains("error")
        || lower.contains("warning")
        || lower.contains("failed")
        || lower.contains("success")
}

pub fn tail_window(raw: &str, ctx: &Context, default_keep: usize) -> String {
    let prepared = prepare_log(raw);
    let lines: Vec<&str> = prepared.lines().collect();
    let keep = ctx.limit(default_keep);
    if lines.len() <= keep {
        return finish(prepared, raw);
    }
    let omitted = lines.len() - keep;
    let mut out = format!("... omitted {} lines ...\n", omitted);
    for line in &lines[lines.len() - keep..] {
        out.push_str(line);
        out.push('\n');
    }
    finish(out, raw)
}
