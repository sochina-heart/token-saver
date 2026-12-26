use super::filter::{diagnostic_requested, group_diagnostics};
use super::match_cmd::{argv_has_flag, bash_argv, first_command, program_name};
use super::{Compactor, Context, ToolInput};

const RUFF_VALUE_FLAGS: &[&str] = &["--config"];
const RUFF_OTHER_SUBCOMMANDS: &[&str] = &[
    "analyze",
    "clean",
    "config",
    "format",
    "generate-shell-completion",
    "help",
    "linter",
    "rule",
    "server",
    "version",
];
const GOLANGCI_VALUE_FLAGS: &[&str] = &[
    "-c",
    "--config",
    "--color",
    "--cpu-profile-path",
    "--mem-profile-path",
    "--trace-path",
];
const GOLANGCI_OTHER_SUBCOMMANDS: &[&str] = &[
    "cache",
    "completion",
    "config",
    "custom",
    "fmt",
    "formatters",
    "help",
    "linters",
    "migrate",
    "version",
];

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
        if diagnostic_requested(&argv) || lint_wants_machine_output(&argv) {
            return Ok(raw.to_string());
        }
        Ok(group_diagnostics(raw, ctx, 10, 30))
    }
}

fn is_lint(argv: &[String]) -> bool {
    let p = program_name(argv.first().map(|s| s.as_str()).unwrap_or(""));
    match p.as_str() {
        "ruff" => is_ruff_check(argv),
        "mypy" | "tsc" | "eslint" | "biome" => !wants_help_or_version(argv),
        "golangci-lint" => is_golangci_run(argv),
        _ => false,
    }
}

fn is_ruff_check(argv: &[String]) -> bool {
    if wants_help_or_version(argv) {
        return false;
    }
    match first_command(argv, RUFF_VALUE_FLAGS) {
        Some("check") => true,
        Some(other) => !RUFF_OTHER_SUBCOMMANDS.contains(&other),
        None => true,
    }
}

fn is_golangci_run(argv: &[String]) -> bool {
    if wants_help_or_version(argv) {
        return false;
    }
    match first_command(argv, GOLANGCI_VALUE_FLAGS) {
        Some("run") => true,
        Some(other) => !GOLANGCI_OTHER_SUBCOMMANDS.contains(&other),
        None => true,
    }
}

fn wants_help_or_version(argv: &[String]) -> bool {
    argv_has_flag(argv, &["-h", "--help", "-V", "--version"])
}

fn lint_wants_machine_output(argv: &[String]) -> bool {
    let p = program_name(argv.first().map(|s| s.as_str()).unwrap_or(""));
    match p.as_str() {
        "ruff" => flag_value_in(
            argv,
            "--output-format",
            &["json", "json-lines", "gitlab", "github", "junit", "sarif"],
        ),
        "eslint" => {
            flag_value_in(argv, "-f", &["json", "json-with-metadata", "junit"])
                || flag_value_in(argv, "--format", &["json", "json-with-metadata", "junit"])
        }
        "biome" => flag_value_in(
            argv,
            "--reporter",
            &["json", "json-pretty", "github", "junit", "sarif", "gitlab"],
        ),
        "golangci-lint" => flag_value_in(
            argv,
            "--out-format",
            &["json", "junit-xml", "checkstyle", "sarif", "code-climate"],
        ),
        _ => false,
    }
}

fn flag_value_in(argv: &[String], flag: &str, values: &[&str]) -> bool {
    let prefix = format!("{flag}=");
    for (i, arg) in argv.iter().enumerate() {
        if arg == flag {
            if argv
                .get(i + 1)
                .is_some_and(|value| values.iter().any(|want| value == want))
            {
                return true;
            }
        } else if let Some(value) = arg.strip_prefix(&prefix) {
            if values.iter().any(|want| value == *want) {
                return true;
            }
        }
    }
    false
}
