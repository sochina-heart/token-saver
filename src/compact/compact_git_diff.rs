use super::match_cmd::{extract_command_str, match_command};
use super::util::strip_ansi;
use super::{Compactor, Context, ToolInput};

pub struct GitDiffCompactor;

impl Compactor for GitDiffCompactor {
    fn name(&self) -> &'static str {
        "git_diff"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(cmd, "git", "diff") {
            return false;
        }
        !(cmd.contains("--stat") || cmd.contains("--name-only") || cmd.contains("--name-status"))
    }

    fn compact(&self, raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        let raw = strip_ansi(raw);
        let lines: Vec<&str> = raw.split('\n').collect();
        let mut out: Vec<String> = Vec::new();
        let mut prev_mode = String::new();

        for line in lines {
            if line.starts_with("diff --git ") {
                continue;
            }
            if line.starts_with("index ") && line.contains("..") {
                continue;
            }

            if let Some(mode) = line.strip_prefix("old mode ") {
                prev_mode = mode.to_string();
                continue;
            }
            if let Some(new_mode) = line.strip_prefix("new mode ") {
                if new_mode != prev_mode {
                    out.push(format!("old mode {}", prev_mode));
                    out.push(line.to_string());
                }
                prev_mode.clear();
                continue;
            }
            if line.starts_with("similarity index ") || line.starts_with("dissimilarity index ") {
                continue;
            }
            out.push(line.to_string());
        }

        while out.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
            out.pop();
        }

        let mut result = out.join("\n");
        if !result.is_empty() {
            result.push('\n');
        }
        if result.len() >= raw.len() {
            return Ok(raw);
        }
        Ok(result)
    }
}
