use super::match_cmd::{extract_command_str, match_command, shell_split};
use super::util::{cap_head_lines, strip_ansi};
use super::{Compactor, Context, ToolInput};

pub struct GitStashCompactor;

impl Compactor for GitStashCompactor {
    fn name(&self) -> &'static str {
        "git_stash"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(cmd, "git", "stash") {
            return false;
        }
        let mut seen_stash = false;
        for p in shell_split(cmd) {
            if p.starts_with('-') {
                continue;
            }
            if !seen_stash {
                if p == "stash" {
                    seen_stash = true;
                }
                continue;
            }
            return p == "list";
        }
        false
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let raw = strip_ansi(raw);
        let lines: Vec<&str> = raw
            .trim()
            .split('\n')
            .filter(|l| !l.trim().is_empty())
            .collect();
        Ok(cap_head_lines(&raw, &lines, ctx.limit(20), "stashes"))
    }
}
