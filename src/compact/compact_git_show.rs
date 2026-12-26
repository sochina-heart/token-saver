use super::match_cmd::{extract_command_str, invocation_argv, match_command, program_name};
use super::util::strip_ansi;
use super::{Compactor, Context, GitDiffCompactor, ToolInput};

const GIT_GLOBAL_VALUE_FLAGS: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--exec-path",
    "--namespace",
    "--super-prefix",
    "--config-env",
];
const GIT_SHOW_VALUE_FLAGS: &[&str] = &[
    "-S",
    "-G",
    "-n",
    "-I",
    "-U",
    "-O",
    "--grep",
    "--author",
    "--committer",
    "--format",
    "--pretty",
    "--max-count",
    "--diff-filter",
    "--output",
    "--relative",
    "--src-prefix",
    "--dst-prefix",
    "--ignore-matching-lines",
    "--unified",
    "--inter-hunk-context",
    "--word-diff-regex",
    "--find-renames",
    "--find-copies",
    "--anchored",
    "--skip-to",
    "--rotate-to",
    "--encoding",
    "--expand-tabs",
    "--abbrev",
];

pub struct GitShowCompactor;

impl Compactor for GitShowCompactor {
    fn name(&self) -> &'static str {
        "git_show"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(cmd, "git", "show") {
            return false;
        }
        !super::compact_git_listing::git_diff_or_show_is_listing(cmd)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        if git_show_targets_blob(&ctx.tool_input) || !looks_like_unified_diff(raw) {
            return Ok(raw.to_string());
        }
        GitDiffCompactor.compact(raw, ctx)
    }
}

fn git_show_targets_blob(tool_input: &ToolInput) -> bool {
    let Some(argv) = invocation_argv(extract_command_str(tool_input)) else {
        return false;
    };
    if argv.is_empty() || program_name(&argv[0]) != "git" {
        return false;
    }
    let Some(show_at) = command_index(&argv, GIT_GLOBAL_VALUE_FLAGS) else {
        return false;
    };
    if argv[show_at] != "show" {
        return false;
    }
    let mut i = show_at + 1;
    while i < argv.len() {
        let p = argv[i].as_str();
        if p == "--" {
            return false;
        }
        if p.starts_with('-') && p != "-" {
            i += flag_width(p, GIT_SHOW_VALUE_FLAGS);
            continue;
        }
        if p.contains(':') {
            return true;
        }
        i += 1;
    }
    false
}

fn command_index(argv: &[String], value_flags: &[&str]) -> Option<usize> {
    let mut i = 1;
    while i < argv.len() {
        let p = argv[i].as_str();
        if p == "--" {
            return (i + 1 < argv.len()).then_some(i + 1);
        }
        if p.starts_with('-') && p != "-" {
            i += flag_width(p, value_flags);
            continue;
        }
        return Some(i);
    }
    None
}

fn flag_width(flag: &str, value_flags: &[&str]) -> usize {
    if flag.contains('=') {
        return 1;
    }
    if value_flags.iter().any(|known| *known == flag) {
        return 2;
    }
    if !flag.starts_with("--") && flag.len() > 2 {
        let short = &flag[..2];
        if value_flags.iter().any(|known| *known == short) {
            return 1;
        }
    }
    1
}

fn looks_like_unified_diff(raw: &str) -> bool {
    let raw = strip_ansi(raw);
    for line in raw.lines() {
        if line.starts_with("diff --git ")
            || line.starts_with("diff --cc ")
            || line.starts_with("diff --combined ")
            || is_unified_hunk_header(line)
        {
            return true;
        }
    }
    false
}

fn is_unified_hunk_header(line: &str) -> bool {
    if let Some(rest) = line.strip_prefix("@@@") {
        return rest.starts_with(' ') || rest.starts_with('-');
    }
    line.starts_with("@@ -") || line.starts_with("@@ +")
}
