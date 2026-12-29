use super::match_cmd::{
    contains_flag, explicit_log_limit, extract_command_str, invocation_argv, match_command,
    shell_split,
};
use super::util::{cap_head_lines, strip_ansi};
use super::{Compactor, Context, GitDiffCompactor, ToolInput};

pub struct GitLogCompactor;

impl Compactor for GitLogCompactor {
    fn name(&self) -> &'static str {
        "git_log"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = resolved_log_cmd(tool_input);
        if !match_command(&cmd, "git", "log") {
            return false;
        }
        !super::compact_git_listing::git_log_is_listing(&cmd)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let raw = strip_ansi(raw);
        let cmd = resolved_log_cmd(&ctx.tool_input);
        if has_patch_intent(&cmd) {
            if has_stat_intent(&cmd) && !has_patch_flag(&cmd) {
                return Ok(raw);
            }
            return GitDiffCompactor.compact(&raw, ctx);
        }
        if has_log_intent_flags(&cmd) {
            return Ok(raw);
        }
        if cmd.contains("--oneline") {
            return Ok(compact_oneline(&raw, &cmd, ctx));
        }
        Ok(compact_full_log(&raw, &cmd, ctx))
    }
}

fn resolved_log_cmd(tool_input: &ToolInput) -> String {
    let cmd = extract_command_str(tool_input);
    if let Some(argv) = invocation_argv(cmd) {
        return argv.join(" ");
    }
    super::match_cmd::producer_command(cmd).unwrap_or_else(|| cmd.to_string())
}

fn has_stat_intent(cmd: &str) -> bool {
    super::match_cmd::cmd_has_any_flag(cmd, &["--stat"])
}

fn has_patch_flag(cmd: &str) -> bool {
    contains_flag(cmd, "-p") || contains_flag(cmd, "--patch")
}

fn has_patch_intent(cmd: &str) -> bool {
    has_stat_intent(cmd) || has_patch_flag(cmd)
}

fn log_cap(cmd: &str, ctx: &Context) -> usize {
    let explicit = explicit_log_limit(cmd);
    if explicit > 0 {
        explicit
    } else {
        ctx.limit(20)
    }
}

fn compact_oneline(raw: &str, cmd: &str, ctx: &Context) -> String {
    let lines: Vec<&str> = raw
        .trim()
        .split('\n')
        .filter(|l| !l.trim().is_empty())
        .collect();
    cap_head_lines(raw, &lines, log_cap(cmd, ctx), "commits")
}

fn compact_full_log(raw: &str, cmd: &str, ctx: &Context) -> String {
    let commits = parse_full_log(raw);
    if commits.is_empty() {
        return raw.to_string();
    }
    let cap = log_cap(cmd, ctx);
    let keep = commits.len().min(cap);
    let mut out = String::new();
    for commit in commits.iter().take(keep) {
        out.push_str(commit);
        out.push('\n');
    }
    if commits.len() > keep {
        out.push_str(&format!("... +{} more commits\n", commits.len() - keep));
    }
    if out.len() > raw.len() {
        raw.to_string()
    } else {
        out
    }
}

fn parse_full_log(raw: &str) -> Vec<String> {
    let mut commits = Vec::new();
    let mut hash = String::new();
    let mut author = String::new();
    let mut title = String::new();
    let mut in_body = false;

    let flush = |commits: &mut Vec<String>, hash: &str, author: &str, title: &str| {
        if hash.is_empty() {
            return;
        }
        let mut line = hash.to_string();
        if !author.is_empty() {
            line.push(' ');
            line.push_str(author);
        }
        if !title.is_empty() {
            line.push(' ');
            line.push_str(title);
        }
        commits.push(line);
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("commit ") {
            flush(&mut commits, &hash, &author, &title);
            hash = rest.split_whitespace().next().unwrap_or("").to_string();
            author.clear();
            title.clear();
            in_body = false;
            continue;
        }
        if hash.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Author: ") {
            author = rest.split('<').next().unwrap_or(rest).trim().to_string();
            continue;
        }
        if line.starts_with("Date:")
            || line.starts_with("Merge:")
            || line.starts_with("AuthorDate:")
        {
            continue;
        }
        if !in_body {
            if line.trim().is_empty() {
                in_body = true;
            }
            continue;
        }
        if title.is_empty() && !line.trim().is_empty() {
            title = line.trim().to_string();
        }
    }
    flush(&mut commits, &hash, &author, &title);
    commits
}

const LOG_INTENT_FLAG_PREFIXES: &[&str] = &[
    "--grep",
    "--author",
    "--committer",
    "--since",
    "--after",
    "--until",
    "--before",
    "-S",
    "-G",
    "--all",
    "--branches",
    "--tags",
    "--remotes",
];

fn has_log_intent_flags(cmd: &str) -> bool {
    let parts = shell_split(cmd);
    for p in &parts {
        for prefix in LOG_INTENT_FLAG_PREFIXES {
            if p == prefix || p.starts_with(&format!("{}=", prefix)) {
                return true;
            }
        }
    }
    false
}
