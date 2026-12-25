use super::filter::{is_error_line, is_warning_line, join_lines, prepare_log};
use super::match_cmd::{bash_argv, program_name};
use super::{Compactor, Context, ToolInput};

pub struct MakeCompactor;

impl Compactor for MakeCompactor {
    fn name(&self) -> &'static str {
        "make"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        bash_argv(tool_name, tool_input)
            .map(|argv| program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) == "make")
            .unwrap_or(false)
    }

    fn compact(&self, raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        let prepared = prepare_log(raw);
        let mut out = Vec::new();
        for line in prepared.lines() {
            if line.contains("Entering directory") || line.contains("Leaving directory") {
                continue;
            }
            if is_error_line(line)
                || is_warning_line(line)
                || line.contains("Error ")
                || line.contains("***")
                || line.contains("Stop.")
            {
                out.push(line.to_string());
            }
        }
        if out.is_empty() {
            return Ok(raw.to_string());
        }
        Ok(join_lines(&out, raw))
    }
}
