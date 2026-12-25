use super::match_cmd::{contains_flag, extract_command_str, match_command, shell_split};
use super::util::strip_ansi;
use super::{Compactor, Context, ToolInput};

const GIT_LOG_MAX_LINES: usize = 20;

pub struct GitLogCompactor;

impl Compactor for GitLogCompactor {
    fn name(&self) -> &'static str {
        "git_log"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(cmd, "git", "log") {
            return false;
        }
        if !cmd.contains("--oneline") {
            return false;
        }
        !(cmd.contains("--stat")
            || cmd.contains("--name-only")
            || cmd.contains("--name-status")
            || contains_flag(cmd, "-p")
            || contains_flag(cmd, "--patch"))
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let raw = strip_ansi(raw);
        let cmd = extract_command_str(&ctx.tool_input);
        if has_log_intent_flags(&cmd) {
            return Ok(raw);
        }
        let lines: Vec<&str> = raw
            .trim()
            .split('\n')
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.len() <= GIT_LOG_MAX_LINES {
            return Ok(raw);
        }
        let mut b = String::new();
        for l in &lines[..GIT_LOG_MAX_LINES] {
            b.push_str(l);
            b.push('\n');
        }
        b.push_str(&format!(
            "... +{} more commits\n",
            lines.len() - GIT_LOG_MAX_LINES
        ));
        Ok(b)
    }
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
