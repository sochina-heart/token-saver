use super::filter::{
    diagnostic_requested, is_error_line, is_warning_line, join_lines, prepare_log,
};
use super::match_cmd::{bash_argv, program_name};
use super::{Compactor, Context, ToolInput};

pub struct GradleCompactor;

impl Compactor for GradleCompactor {
    fn name(&self) -> &'static str {
        "gradle"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        matches!(
            program_name(argv.first().map(|s| s.as_str()).unwrap_or("")).as_str(),
            "gradle" | "gradlew"
        )
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if diagnostic_requested(&argv) {
            return Ok(raw.to_string());
        }
        let prepared = prepare_log(raw);
        let mut out = Vec::new();
        for line in prepared.lines() {
            if drop_gradle_noise(line) && !keep_gradle_line(line) {
                continue;
            }
            if keep_gradle_line(line) || is_error_line(line) || is_warning_line(line) {
                out.push(line.to_string());
            }
        }
        if out.is_empty() {
            return Ok(raw.to_string());
        }
        Ok(join_lines(&out, raw))
    }
}

fn drop_gradle_noise(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("> Task ")
        || t.starts_with("Starting a Gradle Daemon")
        || t.starts_with("Downloading ")
        || t.starts_with("> Configure project")
        || t.contains("% ")
}

fn keep_gradle_line(line: &str) -> bool {
    line.contains("BUILD SUCCESSFUL")
        || line.contains("BUILD FAILED")
        || line.contains("FAILURE:")
        || line.contains("What went wrong")
        || line.contains("tests completed")
        || line.contains("FAILED")
        || line.starts_with("* ")
        || is_error_line(line)
        || is_warning_line(line)
}
