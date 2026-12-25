use super::match_cmd::{extract_command_str, match_command, shell_split};
use super::util::strip_ansi;
use super::{Compactor, Context, ToolInput};

const GIT_STASH_MAX_LINES: usize = 20;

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

    fn compact(&self, raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        let raw = strip_ansi(raw);
        let lines: Vec<&str> = raw
            .trim()
            .split('\n')
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.len() <= GIT_STASH_MAX_LINES {
            return Ok(raw);
        }
        let mut b = String::new();
        for l in &lines[..GIT_STASH_MAX_LINES] {
            b.push_str(l);
            b.push('\n');
        }
        b.push_str(&format!(
            "... +{} more stashes\n",
            lines.len() - GIT_STASH_MAX_LINES
        ));
        Ok(b)
    }
}
