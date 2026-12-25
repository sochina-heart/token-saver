use super::filter::{
    diagnostic_requested, group_diagnostics, is_error_line, join_lines, prepare_log,
};
use super::match_cmd::{bash_argv, first_positional, program_name};
use super::{Compactor, Context, ToolInput};

pub struct CargoCompactor;

impl Compactor for CargoCompactor {
    fn name(&self) -> &'static str {
        "cargo"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        if program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) != "cargo" {
            return false;
        }
        matches!(
            cargo_subcommand(&argv).as_deref(),
            Some("test" | "build" | "check" | "clippy" | "nextest")
        )
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if diagnostic_requested(&argv) {
            return Ok(raw.to_string());
        }
        match cargo_subcommand(&argv).as_deref() {
            Some("test" | "nextest") => Ok(compact_cargo_test(raw, ctx)),
            _ => Ok(group_diagnostics(raw, ctx, 8, 20)),
        }
    }
}

fn cargo_subcommand(argv: &[String]) -> Option<String> {
    let mut i = 1;
    if argv.get(1).map(|s| s.starts_with('+')).unwrap_or(false) {
        i = 2;
    }
    argv.get(i)
        .filter(|s| !s.starts_with('-'))
        .cloned()
        .or_else(|| first_positional(argv).map(|s| s.to_string()))
}

fn compact_cargo_test(raw: &str, ctx: &Context) -> String {
    let prepared = prepare_log(raw);
    let fail_cap = ctx.limit(30);
    let mut out = Vec::new();
    let mut failures = 0usize;
    let mut in_fail = false;
    for line in prepared.lines() {
        if line.starts_with("test ") && line.contains(" ... ok") {
            continue;
        }
        if line.starts_with("Compiling ")
            || line.starts_with("Finished ")
            || line.starts_with("Running ")
        {
            if line.starts_with("Running ") {
                out.push(line.to_string());
            }
            continue;
        }
        if line.contains("FAILED") || line.starts_with("failures:") || line.starts_with("---- ") {
            in_fail = true;
            failures += 1;
            if failures <= fail_cap {
                out.push(line.to_string());
            }
            continue;
        }
        if in_fail {
            if failures <= fail_cap {
                out.push(line.to_string());
            }
            if line.starts_with("test result:") {
                in_fail = false;
            }
            continue;
        }
        if line.starts_with("test result:") || is_error_line(line) || line.contains("error:") {
            out.push(line.to_string());
        }
    }
    if failures > fail_cap {
        out.push(format!("... +{} more failures", failures - fail_cap));
    }
    if out.is_empty() {
        return raw.to_string();
    }
    join_lines(&out, raw)
}
