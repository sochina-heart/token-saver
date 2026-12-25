use super::match_cmd::{extract_command_str, is_numeric, match_command, shell_split};
use super::util::{compact_path, group_by_dir, strip_ansi, truncate_line};
use super::{Compactor, Context, ToolInput};
use std::collections::HashMap;

const GREP_MAX_RESULTS: usize = 50;
const GREP_MAX_PER_FILE: usize = 10;
const GREP_MAX_LINE_LEN: usize = 150;
const HIDDEN_FILES_FOOTER_CAP: usize = 50;

#[derive(Clone, Copy)]
struct GrepLimits {
    max_results: usize,
    max_per_file: usize,
    max_line_len: usize,
    hidden_footer_cap: usize,
}

impl GrepLimits {
    fn from_ctx(ctx: &Context) -> Self {
        Self {
            max_results: ctx.limit(GREP_MAX_RESULTS),
            max_per_file: ctx.limit(GREP_MAX_PER_FILE),
            max_line_len: ctx.limit(GREP_MAX_LINE_LEN),
            hidden_footer_cap: ctx.limit(HIDDEN_FILES_FOOTER_CAP),
        }
    }
}

pub struct GrepCompactor;

impl Compactor for GrepCompactor {
    fn name(&self) -> &'static str {
        "grep"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        match_command(&cmd, "grep", "") || match_command(&cmd, "rg", "")
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let raw = strip_ansi(raw);
        let raw = raw.replace("\n--\n", "\n");

        let cmd = extract_command_str(&ctx.tool_input);
        let pattern = extract_grep_pattern(&cmd);
        let limits = GrepLimits::from_ctx(ctx);

        if has_grep_flag(&cmd, &["l", "files-with-matches"]) {
            return Ok(compact_grep_path_list(&raw));
        }

        let lines: Vec<&str> = raw.split('\n').collect();
        let format = detect_grep_format(&lines);

        match format {
            GrepFormat::PathList => return Ok(compact_grep_path_list(&raw)),
            GrepFormat::ContentOnly => {
                return Ok(compact_grep_content_only(&lines, &pattern, limits))
            }
            _ => {}
        }

        struct Match {
            line_num: String,
            content: String,
            is_context: bool,
        }

        let mut file_order: Vec<String> = Vec::new();
        let mut file_matches: HashMap<String, Vec<Match>> = HashMap::new();
        let mut total_matches = 0usize;
        let mut current_file = String::new();

        for line in &lines {
            if line.trim().is_empty() {
                continue;
            }

            let (file, line_num, content, is_context) = if format == GrepFormat::NoLine {
                match parse_grep_line_no_line_num(line) {
                    Some((file, content)) => (file, String::new(), content.to_string(), false),
                    None => continue,
                }
            } else {
                if let Some((file, line_num, content)) = parse_grep_line(line) {
                    (file, line_num, content, false)
                } else if let Some((file, line_num, content)) =
                    parse_grep_context_line(line, &current_file)
                {
                    (file, line_num, content, true)
                } else {
                    continue;
                }
            };
            if file.is_empty() {
                continue;
            }

            if !is_context {
                current_file = file.clone();
                total_matches += 1;
            }
            if !file_matches.contains_key(&file) {
                file_order.push(file.clone());
            }
            file_matches.entry(file).or_default().push(Match {
                line_num,
                content: truncate_line(content.trim(), limits.max_line_len, &pattern),
                is_context,
            });
        }

        if total_matches == 0 {
            return Ok(raw);
        }

        let files_shown = file_order.len().min(limits.max_results);
        let shown_files: Vec<String> = file_order[..files_shown].to_vec();
        let hidden_files: Vec<String> = file_order[files_shown..].to_vec();

        let real_match_count = |file: &str| -> usize {
            file_matches
                .get(file)
                .map(|ms| ms.iter().filter(|m| !m.is_context).count())
                .unwrap_or(0)
        };

        let mut b = String::new();
        b.push_str(&format!(
            "{} matches in {} files:\n",
            total_matches,
            file_order.len()
        ));

        let mut toc_entries = shown_files.clone();
        toc_entries.sort_by(|a, b| real_match_count(b).cmp(&real_match_count(a)));
        for f in &toc_entries {
            b.push_str(&format!(
                "  {}: {}\n",
                compact_path(f, 60),
                real_match_count(f)
            ));
        }
        b.push('\n');

        let mut accounted_for = 0usize;
        for file in &shown_files {
            let matches = &file_matches[file];
            let display = compact_path(file, 60);
            b.push_str(&format!(
                "{} ({} matches):\n",
                display,
                real_match_count(file)
            ));

            let limit = matches.len().min(limits.max_per_file);
            for m in &matches[..limit] {
                let sep = if m.is_context { "-" } else { ":" };
                if m.line_num.is_empty() {
                    b.push_str(&format!("  {}\n", m.content));
                } else {
                    b.push_str(&format!("  {:>5}{} {}\n", m.line_num, sep, m.content));
                }
            }
            accounted_for += real_match_count(file);
            if matches.len() > limits.max_per_file {
                b.push_str(&format!(
                    "  ... +{} more\n",
                    matches.len() - limits.max_per_file
                ));
            }
            b.push('\n');
        }

        let hidden_matches = total_matches.saturating_sub(accounted_for);
        if !hidden_files.is_empty() {
            b.push_str(&format!(
                "... +{} more matches in {} files\n",
                hidden_matches,
                hidden_files.len()
            ));
            b.push_str(&format!("\nhidden ({}):\n", hidden_files.len()));
            let limit = hidden_files.len().min(limits.hidden_footer_cap);
            let mut hidden_sorted = hidden_files.clone();
            hidden_sorted.sort_by(|a, b| real_match_count(b).cmp(&real_match_count(a)));
            for f in &hidden_sorted[..limit] {
                b.push_str(&format!("  {}: {}\n", f, real_match_count(f)));
            }
            if hidden_files.len() > limits.hidden_footer_cap {
                b.push_str(&format!(
                    "... +{} more\n",
                    hidden_files.len() - limits.hidden_footer_cap
                ));
            }
        }

        if b.len() >= raw.len() {
            return Ok(raw);
        }
        Ok(b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GrepFormat {
    Full,
    NoLine,
    ContentOnly,
    PathList,
}

fn detect_grep_format(lines: &[&str]) -> GrepFormat {
    // Order: Full, NoLine, ContentOnly, PathList
    let mut votes = [0usize; 4];
    let mut sampled = 0usize;
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.splitn(3, ':').collect();
        if parts.len() == 3 && is_numeric(parts[1]) {
            votes[0] += 1;
        } else if parts.len() >= 2 && is_numeric(parts[0]) {
            votes[2] += 1;
        } else if looks_like_grep_context_line(line) {
            votes[0] += 1;
        } else if parts.len() >= 2 && looks_like_path(parts[0]) {
            votes[1] += 1;
        } else if !line.contains(':') && looks_like_path(line) {
            votes[3] += 1;
        } else {
            votes[2] += 1;
        }
        sampled += 1;
        if sampled >= 12 {
            break;
        }
    }

    let formats = [
        GrepFormat::Full,
        GrepFormat::NoLine,
        GrepFormat::ContentOnly,
        GrepFormat::PathList,
    ];
    let mut best = GrepFormat::Full;
    let mut best_count: isize = -1;
    for (i, f) in formats.iter().enumerate() {
        if votes[i] as isize > best_count {
            best = *f;
            best_count = votes[i] as isize;
        }
    }
    best
}

fn looks_like_path(s: &str) -> bool {
    (s.contains('/') || s.contains('.')) && !is_numeric(s)
}

fn looks_like_grep_context_line(line: &str) -> bool {
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] != b'-' {
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j == i + 1 || j >= bytes.len() || bytes[j] != b'-' {
            continue;
        }
        let head = &line[..i];
        if !head.is_empty() && looks_like_path(head) {
            return true;
        }
    }
    false
}

fn parse_grep_line_no_line_num(line: &str) -> Option<(String, &str)> {
    let i = line.find(':')?;
    if i == 0 {
        return None;
    }
    let file = &line[..i];
    if !looks_like_path(file) {
        return None;
    }
    Some((file.to_string(), &line[i + 1..]))
}

fn compact_grep_path_list(raw: &str) -> String {
    let mut paths: Vec<String> = Vec::new();
    for l in raw.trim().split('\n') {
        let l = l.trim();
        if !l.is_empty() {
            paths.push(l.to_string());
        }
    }
    if paths.is_empty() {
        return raw.to_string();
    }
    compact_path_list(&paths)
}

fn compact_grep_content_only(lines: &[&str], pattern: &str, limits: GrepLimits) -> String {
    struct Entry {
        line_num: String,
        content: String,
    }
    let mut entries: Vec<Entry> = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let mut line_num = String::new();
        let content;
        if let Some(i) = line.find(':') {
            if i > 0 && is_numeric(&line[..i]) {
                line_num = line[..i].to_string();
                content = &line[i + 1..];
            } else {
                content = *line;
            }
        } else {
            content = *line;
        }
        entries.push(Entry {
            line_num,
            content: truncate_line(content.trim(), limits.max_line_len, pattern),
        });
    }
    if entries.is_empty() {
        return lines.join("\n");
    }

    let mut b = String::new();
    b.push_str(&format!("{} matches:\n", entries.len()));
    let limit = entries.len().min(limits.max_results);
    for e in &entries[..limit] {
        if e.line_num.is_empty() {
            b.push_str(&format!("  {}\n", e.content));
        } else {
            b.push_str(&format!("  {:>5}: {}\n", e.line_num, e.content));
        }
    }
    if entries.len() > limit {
        b.push_str(&format!("... +{} more\n", entries.len() - limit));
    }
    b
}

fn has_grep_flag(cmd: &str, flags: &[&str]) -> bool {
    let parts = shell_split(cmd);
    if parts.len() < 2 {
        return false;
    }
    for arg in &parts[1..] {
        if !arg.starts_with('-') {
            continue;
        }
        for flag in flags {
            if flag.len() == 1 {
                if arg.starts_with('-') && !arg.starts_with("--") {
                    let rest = arg.strip_prefix('-').unwrap_or(arg);
                    if rest.contains(flag) {
                        return true;
                    }
                }
            } else if arg == &format!("--{}", flag) {
                return true;
            }
        }
    }
    false
}

fn parse_grep_line(line: &str) -> Option<(String, String, String)> {
    let parts: Vec<&str> = line.splitn(3, ':').collect();
    if parts.len() == 3 && is_numeric(parts[1]) {
        return Some((
            parts[0].to_string(),
            parts[1].to_string(),
            parts[2].to_string(),
        ));
    }
    None
}

fn parse_grep_context_line(line: &str, known_file: &str) -> Option<(String, String, String)> {
    if !known_file.is_empty() && line.starts_with(&format!("{}-", known_file)) {
        let rest = &line[known_file.len() + 1..];
        if let Some(dash) = rest.find('-') {
            if dash > 0 && is_numeric(&rest[..dash]) {
                return Some((
                    known_file.to_string(),
                    rest[..dash].to_string(),
                    rest[dash + 1..].to_string(),
                ));
            }
        }
    }
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] != b'-' {
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j == i + 1 || j >= bytes.len() || bytes[j] != b'-' {
            continue;
        }
        let head = &line[..i];
        if head.is_empty() || !looks_like_path(head) {
            continue;
        }
        return Some((
            head.to_string(),
            line[i + 1..j].to_string(),
            line[j + 1..].to_string(),
        ));
    }
    None
}

pub(super) fn extract_grep_pattern(cmd: &str) -> String {
    let parts = shell_split(cmd);
    if parts.len() < 2 {
        return String::new();
    }
    let args = &parts[1..];
    let mut skip_next = false;
    for (i, arg) in args.iter().enumerate() {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(
            arg.as_str(),
            "-e" | "-f"
                | "--type"
                | "-t"
                | "-A"
                | "-B"
                | "-C"
                | "-m"
                | "--max-count"
                | "--glob"
                | "-g"
        ) {
            if arg == "-e" && i + 1 < args.len() {
                return args[i + 1].clone();
            }
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            if arg.starts_with("-e") && arg.len() > 2 {
                return arg[2..].to_string();
            }
            continue;
        }
        return arg.clone();
    }
    String::new()
}

pub(super) fn compact_path_list(paths: &[String]) -> String {
    let groups = group_by_dir(paths);
    let mut b = String::new();
    b.push_str(&format!("{} files:\n\n", paths.len()));
    for g in &groups {
        if g.dir == "." {
            for f in &g.files {
                b.push_str(&format!("{}\n", f));
            }
        } else {
            b.push_str(&format!("{}/\n", g.dir));
            for f in &g.files {
                b.push_str(&format!("  {}\n", f));
            }
        }
    }
    b
}
