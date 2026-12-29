use super::match_cmd::{extract_command_str, shell_split, strip_prog_path};
use super::util::strip_ansi;
use super::ToolInput;

/// Default compression level. Matches the historical fixed thresholds.
pub const DEFAULT_LEVEL: u8 = 2;
pub const MIN_LEVEL: u8 = 0;
pub const MAX_LEVEL: u8 = 4;

/// Compression aggressiveness. `0` disables compaction; higher values keep less.
///
/// New compactors should not add fields to a global table. Read the current
/// level from [`super::Context`] and scale their own level-2 defaults with
/// [`CompressionLevel::scale`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressionLevel(u8);

impl CompressionLevel {
    pub const DEFAULT: Self = Self(DEFAULT_LEVEL);

    pub fn parse_i64(n: i64) -> Result<Self, String> {
        if n < MIN_LEVEL as i64 || n > MAX_LEVEL as i64 {
            return Err(format!(
                "compression level must be {}..={}, got {}",
                MIN_LEVEL, MAX_LEVEL, n
            ));
        }
        Ok(Self(n as u8))
    }

    pub fn get(self) -> u8 {
        self.0
    }

    pub fn is_off(self) -> bool {
        self.0 == 0
    }

    /// Scale a level-2 default. Level 1 doubles the keep-budget; level 3+ halves it.
    pub fn scale(self, default_at_level_2: usize) -> usize {
        let n = match self.0 {
            0 | 1 => default_at_level_2.saturating_mul(2),
            2 => default_at_level_2,
            _ => default_at_level_2 / 2,
        };
        n.max(1)
    }

    /// Unmatched lossless cleanup starts at level 3 so default level 2 stays unchanged.
    pub fn normalize_unmatched(self) -> bool {
        self.0 >= 3
    }

    /// Level 4 truncates unmatched long logs after cleanup.
    pub fn truncate_unmatched(self) -> bool {
        self.0 >= 4
    }

    pub fn unmatched_min_lines(self) -> usize {
        self.scale(80)
    }

    pub fn unmatched_head(self) -> usize {
        self.scale(40)
    }

    pub fn unmatched_tail(self) -> usize {
        self.scale(20)
    }

    /// Character floor for unmatched few-line output. Level 4 keeps 4000 bytes.
    pub fn unmatched_min_chars(self) -> usize {
        self.scale(8000)
    }

    pub fn unmatched_head_chars(self) -> usize {
        self.scale(2000)
    }

    pub fn unmatched_tail_chars(self) -> usize {
        self.scale(1000)
    }
}

impl Default for CompressionLevel {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Strip ANSI, collapse CR progress redraws, and drop adjacent duplicate lines.
pub fn normalize_output(raw: &str) -> String {
    let stripped = strip_ansi(raw);
    let mut lines: Vec<String> = Vec::new();
    for line in stripped.split('\n') {
        let cleaned = collapse_progress_line(line);
        if lines.last().map(|prev| prev == &cleaned).unwrap_or(false) {
            continue;
        }
        lines.push(cleaned);
    }
    let mut out = lines.join("\n");
    if raw.ends_with('\n') && !out.ends_with('\n') {
        out.push('\n');
    }
    keep_if_shorter(out, raw)
}

fn collapse_progress_line(line: &str) -> String {
    let line = line.strip_suffix('\r').unwrap_or(line);
    match line.rfind('\r') {
        Some(idx) => line[idx + 1..].to_string(),
        None => line.to_string(),
    }
}

/// Keep a head window, a tail window, and a visible omission count.
pub fn truncate_unmatched(raw: &str, level: CompressionLevel) -> String {
    let lines: Vec<&str> = raw.split('\n').collect();
    let logical = if raw.ends_with('\n') && lines.last() == Some(&"") {
        lines.len() - 1
    } else {
        lines.len()
    };
    let min_lines = level.unmatched_min_lines();
    let head = level.unmatched_head();
    let tail = level.unmatched_tail();
    if logical <= min_lines || head + tail >= logical {
        return raw.to_string();
    }
    let tail_start = logical - tail;
    let mut kept_middle: Vec<&str> = Vec::new();
    for line in &lines[head..tail_start] {
        if keep_on_truncate(line) {
            kept_middle.push(*line);
        }
    }
    let omitted = (tail_start - head) - kept_middle.len();
    if omitted == 0 {
        return raw.to_string();
    }
    let mut out = String::new();
    for line in &lines[..head] {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(&format!("... omitted {} lines ...\n", omitted));
    for line in &kept_middle {
        out.push_str(line);
        out.push('\n');
    }
    for line in &lines[tail_start..logical] {
        out.push_str(line);
        out.push('\n');
    }
    keep_if_shorter(out, raw)
}

/// Keep a head window, a tail window, and a visible omitted-character count.
/// Used when unmatched output is too long in bytes but too short in lines.
pub fn truncate_unmatched_chars(raw: &str, level: CompressionLevel) -> String {
    let min_chars = level.unmatched_min_chars();
    let head = level.unmatched_head_chars();
    let tail = level.unmatched_tail_chars();
    if raw.len() <= min_chars || head + tail >= raw.len() {
        return raw.to_string();
    }
    let head_end = floor_char_boundary(raw, head);
    let tail_start = ceil_char_boundary(raw, raw.len().saturating_sub(tail));
    if tail_start <= head_end {
        return raw.to_string();
    }
    let omitted = tail_start - head_end;
    let mut out = String::new();
    out.push_str(&raw[..head_end]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!("... omitted {} chars ...\n", omitted));
    out.push_str(&raw[tail_start..]);
    if raw.ends_with('\n') && !out.ends_with('\n') {
        out.push('\n');
    }
    keep_if_shorter(out, raw)
}

pub fn logical_line_count(raw: &str) -> usize {
    let lines: Vec<&str> = raw.split('\n').collect();
    if raw.ends_with('\n') && lines.last() == Some(&"") {
        lines.len() - 1
    } else {
        lines.len()
    }
}

/// YAML CLI output must stay parseable, so unmatched cleanup skips it.
pub fn keeps_yaml_output(tool_input: &ToolInput) -> bool {
    command_wants_yaml(extract_command_str(tool_input))
}

/// JSON CLI output is compacted separately so the result stays parseable.
pub fn wants_json_compaction(tool_input: &ToolInput, raw: &str) -> bool {
    command_wants_json(extract_command_str(tool_input)) || looks_like_json_output(raw)
}

fn command_wants_json(cmd: &str) -> bool {
    command_wants_format(cmd, "json")
}

fn command_wants_yaml(cmd: &str) -> bool {
    command_wants_format(cmd, "yaml")
}

fn command_wants_format(cmd: &str, format: &str) -> bool {
    let parts = shell_split(cmd);
    let mut i = 0;
    while i < parts.len() {
        let part = parts[i].as_str();
        if format == "json"
            && (part == "--json" || part.starts_with("--json=") || part == "-o=json")
        {
            return true;
        }
        if part == format!("--output={format}") || part == format!("-o={format}") {
            return true;
        }
        if (part == "--output" || part == "-o")
            && parts.get(i + 1).map(|v| v == format).unwrap_or(false)
        {
            return true;
        }
        i += 1;
    }
    false
}

fn looks_like_json_output(raw: &str) -> bool {
    let trimmed = raw.trim_start();
    if trimmed.starts_with('{') {
        return true;
    }
    let Some(rest) = trimmed.strip_prefix('[') else {
        return false;
    };
    matches!(
        rest.trim_start().chars().next(),
        Some('{' | '[' | '"' | ']' | '-' | 't' | 'f' | 'n') | Some('0'..='9')
    )
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// Failures, warnings, file coordinates, and conclusion lines stay visible at level 4.
fn keep_on_truncate(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.contains("error")
        || lower.contains("failed")
        || lower.contains("failure")
        || lower.contains("panic")
        || lower.contains("assertion")
        || lower.contains("warning")
        || line.contains("[ERROR]")
        || line.contains("[WARNING]")
        || line.contains("BUILD SUCCESS")
        || line.contains("BUILD FAILURE")
        || line.contains("test result:")
    {
        return true;
    }
    looks_like_coord_line(line)
}

fn looks_like_coord_line(line: &str) -> bool {
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b':' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
            return true;
        }
    }
    false
}

/// Return `out` unless it is longer than `raw`.
pub fn keep_if_shorter(out: String, raw: &str) -> String {
    if out.len() > raw.len() {
        raw.to_string()
    } else {
        out
    }
}

/// File bodies must stay intact so later edits still see the original bytes.
pub fn protects_file_body(tool_name: &str, tool_input: &ToolInput) -> bool {
    if tool_name == "Read" {
        return true;
    }
    if tool_name != "Bash" {
        return false;
    }
    is_file_read_command(extract_command_str(tool_input))
}

fn is_file_read_command(cmd: &str) -> bool {
    if let Some(producer) = super::match_cmd::producer_command(cmd) {
        return producer_reads_file(&producer);
    }
    split_compound_segments(cmd)
        .iter()
        .any(|segment| producer_reads_file(segment))
}

fn producer_reads_file(cmd: &str) -> bool {
    let producer = if let Some(i) = cmd.rfind('|') {
        let left = cmd[..i].trim();
        if left.is_empty() {
            cmd
        } else {
            left
        }
    } else {
        cmd
    };
    let parts = shell_split(producer);
    let mut i = 0;
    while i < parts.len() && parts[i].contains('=') && !parts[i].starts_with('-') {
        i += 1;
    }
    if i < parts.len() && strip_prog_path(&parts[i]) == "rtk" {
        i += 1;
    }
    if i >= parts.len() {
        return false;
    }
    match strip_prog_path(&parts[i]) {
        // `read` also covers `rtk read` after the rtk prefix is stripped above.
        "cat" | "sed" | "nl" | "head" | "less" | "more" | "read" => true,
        "tail" => tail_reads_source(&parts[i + 1..]),
        _ => false,
    }
}

fn split_compound_segments(cmd: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let r = chars[i];
        if escaped {
            cur.push(r);
            escaped = false;
            i += 1;
            continue;
        }
        if r == '\\' && !in_single {
            escaped = true;
            cur.push(r);
            i += 1;
            continue;
        }
        if r == '\'' && !in_double {
            in_single = !in_single;
            cur.push(r);
        } else if r == '"' && !in_single {
            in_double = !in_double;
            cur.push(r);
        } else if !in_single && !in_double && (r == ';' || r == '\n') {
            if !cur.trim().is_empty() {
                segments.push(cur.trim().to_string());
            }
            cur.clear();
        } else if !in_single
            && !in_double
            && ((r == '&' && i + 1 < chars.len() && chars[i + 1] == '&')
                || (r == '|' && i + 1 < chars.len() && chars[i + 1] == '|'))
        {
            if !cur.trim().is_empty() {
                segments.push(cur.trim().to_string());
            }
            cur.clear();
            i += 2;
            continue;
        } else {
            cur.push(r);
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        segments.push(cur.trim().to_string());
    }
    segments
}

fn tail_reads_source(args: &[String]) -> bool {
    let mut path = "";
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "-n" || arg == "-c" || arg == "--lines" || arg == "--bytes" {
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        path = arg;
    }
    if path.is_empty() {
        return true;
    }
    !looks_like_log_path(path)
}

fn looks_like_log_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".log")
        || lower.contains("/log/")
        || lower.contains("journal")
        || lower.ends_with(".out")
}
