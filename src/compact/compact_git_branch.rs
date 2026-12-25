use super::match_cmd::{extract_command_str, match_command, shell_split};
use super::util::strip_ansi;
use super::{Compactor, Context, ToolInput};

const GIT_BRANCH_MAX_LINES: usize = 20;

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

    fn compact(&self, raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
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
        if kept.len() <= GIT_BRANCH_MAX_LINES {
            return Ok(format!("{}\n", kept.join("\n")));
        }
        let mut b = String::new();
        for l in &kept[..GIT_BRANCH_MAX_LINES] {
            b.push_str(l);
            b.push('\n');
        }
        b.push_str(&format!(
            "... +{} more branches\n",
            kept.len() - GIT_BRANCH_MAX_LINES
        ));
        Ok(b)
    }
}
