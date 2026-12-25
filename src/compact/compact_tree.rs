use super::match_cmd::{extract_command_str, match_command};
use super::{Compactor, Context, ToolInput};

const TREE_MAX_LINES: usize = 200;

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

    fn compact(&self, raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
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
        if out.len() > TREE_MAX_LINES {
            let truncated = &out[..TREE_MAX_LINES];
            let mut res = truncated.join("\n");
            res.push_str(&format!(
                "\n... +{} more entries",
                out.len() - TREE_MAX_LINES
            ));
            return Ok(format!("{}\n", res));
        }
        Ok(format!("{}\n", out.join("\n")))
    }
}
