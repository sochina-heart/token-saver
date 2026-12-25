use super::match_cmd::{extract_command_str, match_command, shell_split};
use super::util::{cap_head_lines, strip_ansi};
use super::{Compactor, Context, ToolInput};

pub struct GitBranchCompactor;

impl Compactor for GitBranchCompactor {
    fn name(&self) -> &'static str {
        "git_branch"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(cmd, "git", "branch") {
            return false;
        }
        for p in shell_split(cmd) {
            match p.as_str() {
                "-d" | "-D" | "-m" | "-M" | "-c" | "-C" | "--delete" | "--move" | "--copy"
                | "--edit-description" => return false,
                _ => {}
            }
            if p.starts_with("--set-upstream")
                || p.starts_with("--unset-upstream")
                || p.starts_with("--format")
            {
                return false;
            }
        }
        true
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let raw = strip_ansi(raw);
        let mut kept: Vec<&str> = Vec::new();
        for line in raw.split('\n') {
            if line.trim().is_empty() {
                continue;
            }
            if line.contains("/HEAD -> ") {
                continue;
            }
            kept.push(line);
        }
        if kept.is_empty() {
            return Ok(raw);
        }
        let max_lines = ctx.limit(20);
        if kept.len() <= max_lines {
            return Ok(format!("{}\n", kept.join("\n")));
        }
        Ok(cap_head_lines(&raw, &kept, max_lines, "branches"))
    }
}
