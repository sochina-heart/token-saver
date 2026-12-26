use super::match_cmd::{cmd_has_any_flag, extract_command_str, match_command};
use super::ToolInput;

/// Listing flags whose `git diff` / `git show` output is not a unified diff.
pub(crate) const GIT_DIFF_SHOW_LISTING_FLAGS: &[&str] = &[
    "--stat",
    "--name-only",
    "--name-status",
    "--numstat",
    "--shortstat",
    "--summary",
    "--raw",
    "--dirstat",
    "--compact-summary",
];

/// Listing flags whose `git log` output is a file list or change summary.
/// `--stat` stays matched; compaction then returns the original stat listing.
pub(crate) const GIT_LOG_LISTING_FLAGS: &[&str] = &[
    "--name-only",
    "--name-status",
    "--numstat",
    "--shortstat",
    "--summary",
    "--raw",
    "--dirstat",
    "--compact-summary",
];

pub(crate) fn git_diff_or_show_is_listing(cmd: &str) -> bool {
    cmd_has_any_flag(cmd, GIT_DIFF_SHOW_LISTING_FLAGS)
}

pub(crate) fn git_log_is_listing(cmd: &str) -> bool {
    cmd_has_any_flag(cmd, GIT_LOG_LISTING_FLAGS)
}

/// File listings and change summaries must stay intact, including at level 4.
pub(crate) fn git_listing_keeps_raw_output(tool_name: &str, tool_input: &ToolInput) -> bool {
    if tool_name != "Bash" {
        return false;
    }
    let cmd = extract_command_str(tool_input);
    ((match_command(cmd, "git", "diff") || match_command(cmd, "git", "show"))
        && git_diff_or_show_is_listing(cmd))
        || (match_command(cmd, "git", "log") && git_log_keeps_raw_cmd(cmd))
}

fn git_log_keeps_raw_cmd(cmd: &str) -> bool {
    git_log_is_listing(cmd) || cmd_has_any_flag(cmd, &["--stat"])
}
