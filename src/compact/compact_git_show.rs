use super::match_cmd::{extract_command_str, match_command};
use super::{Compactor, Context, GitDiffCompactor, ToolInput};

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
        !(cmd.contains("--stat") || cmd.contains("--name-only") || cmd.contains("--name-status"))
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        GitDiffCompactor.compact(raw, ctx)
    }
}
