use super::match_cmd::{
    explicit_log_limit, extract_command_str, invocation_argv, match_command, shell_split,
};
use super::util::strip_ansi;
use super::{Compactor, Context, ToolInput};

pub struct GitReflogCompactor;

impl Compactor for GitReflogCompactor {
    fn name(&self) -> &'static str {
        "git_reflog"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(cmd, "git", "reflog") {
            return false;
        }
        for p in shell_split(cmd) {
            if p == "expire" || p == "delete" || p == "exists" {
                return false;
            }
        }
        true
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let raw = strip_ansi(raw);
        let lines: Vec<&str> = raw
            .trim()
            .split('\n')
            .filter(|l| !l.trim().is_empty())
            .collect();
        let mut cap_n = ctx.limit(20);
        let cmd = extract_command_str(&ctx.tool_input);
        let resolved = invocation_argv(cmd)
            .map(|argv| argv.join(" "))
            .unwrap_or_else(|| cmd.to_string());
        let explicit = explicit_log_limit(&resolved);
        if explicit > cap_n {
            cap_n = explicit;
        }
        if lines.len() <= cap_n {
            return Ok(raw);
        }
        let mut b = String::new();
        for l in &lines[..cap_n] {
            b.push_str(l);
            b.push('\n');
        }
        b.push_str(&format!(
            "... +{} more reflog entries\n",
            lines.len() - cap_n
        ));
        Ok(b)
    }
}
