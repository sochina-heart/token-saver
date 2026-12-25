use super::filter::{diagnostic_requested, group_diagnostics};
use super::match_cmd::{bash_argv, first_positional, program_name};
use super::{Compactor, Context, ToolInput};

pub struct LintCompactor;

impl Compactor for LintCompactor {
    fn name(&self) -> &'static str {
        "lint"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        is_lint(&argv)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if diagnostic_requested(&argv) {
            return Ok(raw.to_string());
        }
        Ok(group_diagnostics(raw, ctx, 10, 30))
    }
}

fn is_lint(argv: &[String]) -> bool {
    let p = program_name(argv.first().map(|s| s.as_str()).unwrap_or(""));
    match p.as_str() {
        "ruff" => first_positional(argv) == Some("check") || argv.iter().any(|a| a == "check"),
        "mypy" | "tsc" | "eslint" | "biome" => true,
        "golangci-lint" => true,
        _ => false,
    }
}
