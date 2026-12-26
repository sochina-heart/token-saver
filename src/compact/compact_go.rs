use super::filter::{
    diagnostic_requested, group_diagnostics, is_error_line, join_lines, prepare_log,
};
use super::match_cmd::{bash_argv, first_command, program_name};
use super::{Compactor, Context, ToolInput};

const GO_VALUE_FLAGS: &[&str] = &["-C"];

pub struct GoCompactor;

impl Compactor for GoCompactor {
    fn name(&self) -> &'static str {
        "go"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) == "go"
            && matches!(first_command(&argv, GO_VALUE_FLAGS), Some("test" | "build"))
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if diagnostic_requested(&argv) {
            return Ok(raw.to_string());
        }
        if first_command(&argv, GO_VALUE_FLAGS) == Some("build") {
            return Ok(group_diagnostics(raw, ctx, 8, 20));
        }
        let prepared = prepare_log(raw);
        let mut out = Vec::new();
        for line in prepared.lines() {
            if line.starts_with("ok  ") || line.starts_with("?   ") {
                continue;
            }
            if line.starts_with("FAIL")
                || line.contains("--- FAIL")
                || is_error_line(line)
                || line.contains(".go:")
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
