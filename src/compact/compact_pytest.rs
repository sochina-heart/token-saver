use super::filter::{diagnostic_requested, is_error_line, join_lines, prepare_log};
use super::match_cmd::{bash_argv, program_name};
use super::{Compactor, Context, ToolInput};

pub struct PytestCompactor;

impl Compactor for PytestCompactor {
    fn name(&self) -> &'static str {
        "pytest"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) == "pytest"
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if diagnostic_requested(&argv) || argv.iter().any(|p| p == "--collect-only") {
            return Ok(raw.to_string());
        }
        let prepared = prepare_log(raw);
        let fail_cap = ctx.limit(20);
        let mut out = Vec::new();
        let mut in_fail = false;
        let mut failures = 0usize;
        for line in prepared.lines() {
            if line.contains("FAILURES") || line.contains("ERRORS") {
                in_fail = true;
                out.push(line.to_string());
                continue;
            }
            if is_pytest_summary(line) {
                in_fail = false;
                out.push(line.to_string());
                continue;
            }
            if in_fail {
                if line.starts_with("_") && line.contains("_") {
                    failures += 1;
                }
                if failures <= fail_cap {
                    out.push(line.to_string());
                }
                continue;
            }
            if line.contains("FAILED") || is_error_line(line) {
                out.push(line.to_string());
            }
        }
        if failures > fail_cap {
            out.push(format!("... +{} more failures", failures - fail_cap));
        }
        if out.is_empty() {
            return Ok(raw.to_string());
        }
        Ok(join_lines(&out, raw))
    }
}

fn is_pytest_summary(line: &str) -> bool {
    let t = line.trim();
    (t.contains(" passed") || t.contains(" failed") || t.contains(" error"))
        && (t.contains(" in ") || t.starts_with('='))
}
