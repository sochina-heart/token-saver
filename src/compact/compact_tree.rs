use super::match_cmd::{extract_command_str, match_command};
use super::util::cap_head_lines;
use super::{Compactor, Context, ToolInput};

pub struct TreeCompactor;

impl Compactor for TreeCompactor {
    fn name(&self) -> &'static str {
        "tree"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        match_command(&extract_command_str(tool_input), "tree", "")
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let mut out: Vec<&str> = Vec::new();
        for line in raw.split('\n') {
            if line.contains("director") && line.contains("file") {
                continue;
            }
            out.push(line);
        }
        while out.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
            out.pop();
        }
        let max_lines = ctx.limit(200);
        if out.len() > max_lines {
            let capped = cap_head_lines(raw, &out, max_lines, "entries");
            return Ok(capped);
        }
        Ok(format!("{}\n", out.join("\n")))
    }
}
