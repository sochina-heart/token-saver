use super::match_cmd::{extract_command_str, match_command};
use super::util::strip_ansi;
use super::{Compactor, Context, ToolInput};

pub struct GitDiffCompactor;

impl Compactor for GitDiffCompactor {
    fn name(&self) -> &'static str {
        "git_diff"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(cmd, "git", "diff") {
            return false;
        }
        !super::compact_git_listing::git_diff_or_show_is_listing(cmd)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_unified_diff(raw, ctx))
    }
}

pub fn compact_unified_diff(raw: &str, ctx: &Context) -> String {
    let raw = strip_ansi(raw);
    let lines: Vec<&str> = raw.split('\n').collect();
    let mut out: Vec<String> = Vec::new();
    let mut prev_mode = String::new();

    for line in lines {
        if line.starts_with("diff --git ") {
            continue;
        }
        if line.starts_with("index ") && line.contains("..") {
            continue;
        }

        if let Some(mode) = line.strip_prefix("old mode ") {
            prev_mode = mode.to_string();
            continue;
        }
        if let Some(new_mode) = line.strip_prefix("new mode ") {
            if new_mode != prev_mode {
                out.push(format!("old mode {}", prev_mode));
                out.push(line.to_string());
            }
            prev_mode.clear();
            continue;
        }
        if line.starts_with("similarity index ") || line.starts_with("dissimilarity index ") {
            continue;
        }
        out.push(line.to_string());
    }

    while out.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        out.pop();
    }

    let stripped = if out.is_empty() {
        String::new()
    } else {
        let mut result = out.join("\n");
        result.push('\n');
        result
    };
    let shortened = if stripped.lines().count() > ctx.limit(160) {
        shrink_long_diff(&stripped, ctx)
    } else {
        stripped
    };
    if shortened.len() >= raw.len() {
        raw
    } else {
        shortened
    }
}

fn shrink_long_diff(raw: &str, ctx: &Context) -> String {
    let max_files = ctx.limit(20);
    let max_lines = ctx.limit(80);
    let mut files: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut in_hunk = false;

    for line in raw.lines() {
        let starts_file = line.starts_with("--- ")
            || line.starts_with("new file mode ")
            || line.starts_with("deleted file mode ")
            || line.starts_with("rename from ")
            || line.starts_with("Binary files ");
        if starts_file
            && current.iter().any(|l| {
                l.starts_with("+++ ") || l.starts_with("@@") || l.starts_with("Binary files ")
            })
        {
            files.push(std::mem::take(&mut current));
            in_hunk = false;
        }
        if line.starts_with("--- ") || line.starts_with("+++ ") {
            in_hunk = false;
        }
        if line.starts_with("@@") {
            in_hunk = true;
            current.push(line.to_string());
            continue;
        }
        if in_hunk && line.starts_with(' ') {
            continue;
        }
        current.push(line.to_string());
    }
    if !current.is_empty() {
        files.push(current);
    }

    let total_files = files.len();
    let mut out: Vec<String> = Vec::new();
    for file in files.iter().take(max_files) {
        if file.len() <= max_lines {
            out.extend(file.iter().cloned());
            continue;
        }
        out.extend(file.iter().take(max_lines).cloned());
        out.push(format!("... +{} more diff lines", file.len() - max_lines));
    }
    if total_files > max_files {
        out.push(format!("... +{} more files", total_files - max_files));
    }
    let mut result = out.join("\n");
    if !result.is_empty() {
        result.push('\n');
    }
    result
}
