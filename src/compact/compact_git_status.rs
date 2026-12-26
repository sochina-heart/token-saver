use super::match_cmd::{extract_command_str, invocation_argv, match_command, shell_split};
use super::util::strip_ansi;
use super::{Compactor, Context, ToolInput};

pub struct GitStatusCompactor;

impl Compactor for GitStatusCompactor {
    fn name(&self) -> &'static str {
        "git_status"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(cmd, "git", "status") {
            return false;
        }
        !git_status_keeps_raw_cmd(cmd)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_human_status(&strip_ansi(raw), ctx.limit(15)))
    }
}

/// Machine-readable, NUL-separated, or verbose `git status` must stay intact.
pub(crate) fn git_status_keeps_raw_output(tool_name: &str, tool_input: &ToolInput) -> bool {
    if tool_name != "Bash" {
        return false;
    }
    let cmd = extract_command_str(tool_input);
    match_command(cmd, "git", "status") && git_status_keeps_raw_cmd(cmd)
}

fn git_status_keeps_raw_cmd(cmd: &str) -> bool {
    git_status_is_porcelain_cmd(cmd) || git_status_is_verbose_cmd(cmd)
}

fn git_status_is_porcelain_cmd(cmd: &str) -> bool {
    let parts = invocation_argv(cmd).unwrap_or_else(|| shell_split(cmd));
    for field in parts.iter().skip(1) {
        if field == "--" {
            break;
        }
        if field == "--porcelain"
            || field == "--short"
            || field == "-z"
            || field.starts_with("--porcelain=")
            || is_short_status_cluster(field)
        {
            return true;
        }
    }
    false
}

fn git_status_is_verbose_cmd(cmd: &str) -> bool {
    let parts = invocation_argv(cmd).unwrap_or_else(|| shell_split(cmd));
    for field in parts.iter().skip(1) {
        if field == "--" {
            break;
        }
        if field == "--verbose" || is_verbose_status_cluster(field) {
            return true;
        }
    }
    false
}

fn is_short_status_cluster(field: &str) -> bool {
    is_status_short_cluster(field) && field.contains('s')
}

fn is_verbose_status_cluster(field: &str) -> bool {
    is_status_short_cluster(field) && field.contains('v')
}

fn is_status_short_cluster(field: &str) -> bool {
    field.starts_with('-')
        && !field.starts_with("--")
        && field.len() > 1
        && field.as_bytes()[1..].iter().all(u8::is_ascii_alphabetic)
}

#[derive(Default)]
struct StatusCategory {
    header: &'static str,
    files: Vec<String>,
}

fn compact_human_status(raw: &str, max_files: usize) -> String {
    let mut branch_line = String::new();
    let mut clean_msg = String::new();
    let mut stash_lines: Vec<String> = Vec::new();
    let mut category = "";
    let mut staged = StatusCategory {
        header: "Changes to be committed:",
        ..Default::default()
    };
    let mut not_staged = StatusCategory {
        header: "Changes not staged for commit:",
        ..Default::default()
    };
    let mut untracked = StatusCategory {
        header: "Untracked files:",
        ..Default::default()
    };
    let mut unmerged = StatusCategory {
        header: "Unmerged paths:",
        ..Default::default()
    };
    let mut ignored = StatusCategory {
        header: "Ignored files:",
        ..Default::default()
    };

    for line in raw.split('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.starts_with("On branch ") || trimmed.starts_with("HEAD detached") {
            branch_line = trimmed.to_string();
            continue;
        }
        if trimmed.starts_with("Your branch is ahead")
            || trimmed.starts_with("Your branch is behind")
            || trimmed.starts_with("Your branch and ")
            || trimmed.starts_with("Your branch is up to date")
        {
            continue;
        }
        if trimmed.starts_with("Your stash ") || trimmed.starts_with("stash@{") {
            stash_lines.push(trimmed.to_string());
            continue;
        }
        if trimmed.starts_with('(') {
            continue;
        }

        if trimmed.starts_with("Changes to be committed") {
            category = "staged";
            continue;
        }
        if trimmed.starts_with("Changes not staged") {
            category = "notStaged";
            continue;
        }
        if trimmed.starts_with("Untracked files") {
            category = "untracked";
            continue;
        }
        if trimmed.starts_with("Unmerged paths") {
            category = "unmerged";
            continue;
        }
        if trimmed.starts_with("Ignored files") {
            category = "ignored";
            continue;
        }

        if trimmed.starts_with("nothing to commit")
            || trimmed.starts_with("nothing added")
            || trimmed.starts_with("no changes")
        {
            clean_msg = trimmed.to_string();
            continue;
        }

        let entry = trimmed;
        match category {
            "staged" => staged.files.push(entry.to_string()),
            "notStaged" => not_staged.files.push(entry.to_string()),
            "untracked" => untracked.files.push(format!("untracked:  {}", entry)),
            "unmerged" => unmerged.files.push(entry.to_string()),
            "ignored" => ignored.files.push(entry.to_string()),
            _ => {}
        }
    }

    let has_files = !staged.files.is_empty()
        || !not_staged.files.is_empty()
        || !untracked.files.is_empty()
        || !unmerged.files.is_empty()
        || !ignored.files.is_empty();

    let mut b = String::new();
    if !branch_line.is_empty() {
        b.push_str(&branch_line);
        b.push('\n');
    }

    if !has_files {
        if clean_msg.is_empty() && stash_lines.is_empty() {
            return raw.to_string();
        }
        if !clean_msg.is_empty() {
            b.push('\n');
            b.push_str(&clean_msg);
            b.push('\n');
        }
        append_stash_lines(&mut b, &stash_lines);
        return b;
    }

    write_category(&mut b, &staged, max_files);
    write_category(&mut b, &not_staged, max_files);
    write_category(&mut b, &unmerged, max_files);
    write_category(&mut b, &untracked, max_files);
    write_category(&mut b, &ignored, max_files);
    append_stash_lines(&mut b, &stash_lines);
    b
}

fn append_stash_lines(b: &mut String, stash_lines: &[String]) {
    if stash_lines.is_empty() {
        return;
    }
    if !b.is_empty() && !b.ends_with('\n') {
        b.push('\n');
    }
    if !b.is_empty() {
        b.push('\n');
    }
    for line in stash_lines {
        b.push_str(line);
        b.push('\n');
    }
}

fn write_category(b: &mut String, cat: &StatusCategory, max_files: usize) {
    if cat.files.is_empty() {
        return;
    }
    b.push('\n');
    b.push_str(cat.header);
    b.push('\n');
    let limit = max_files.min(cat.files.len());
    for f in &cat.files[..limit] {
        b.push_str(&format!("\t{}\n", f));
    }
    if cat.files.len() > max_files {
        b.push_str(&format!("\t... +{} more\n", cat.files.len() - max_files));
    }
}
