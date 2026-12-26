use super::filter::{is_error_line, join_lines, prepare_log};
use super::match_cmd::{bash_argv, first_command, program_name};
use super::{Compactor, Context, ToolInput};

const PIP_VALUE_FLAGS: &[&str] = &[
    "--python",
    "--log",
    "--proxy",
    "--retries",
    "--timeout",
    "--exists-action",
    "--trusted-host",
    "--cert",
    "--client-cert",
    "--cache-dir",
    "--keyring-provider",
    "--use-feature",
    "--use-deprecated",
];
const UV_VALUE_FLAGS: &[&str] = &[
    "--directory",
    "--project",
    "--cache-dir",
    "--config-file",
    "--python",
    "--color",
    "--allow-insecure-host",
];
const POETRY_VALUE_FLAGS: &[&str] = &["-C", "--directory"];

pub struct PythonInstallCompactor;

impl Compactor for PythonInstallCompactor {
    fn name(&self) -> &'static str {
        "py_install"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        is_python_install(&argv)
    }

    fn compact(&self, raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        let prepared = prepare_log(raw);
        let mut out = Vec::new();
        for line in prepared.lines() {
            if drop_install_noise(line) && !is_error_line(line) {
                continue;
            }
            if is_error_line(line)
                || line.contains("Successfully installed")
                || line.contains("Installed ")
                || line.contains("Uninstalled ")
                || line.contains("Requirement already satisfied")
                || line.starts_with(" + ")
                || line.starts_with("Resolved ")
            {
                if line.contains("Requirement already satisfied") {
                    continue;
                }
                out.push(line.to_string());
            }
        }
        if out.is_empty() {
            return Ok(raw.to_string());
        }
        Ok(join_lines(&out, raw))
    }
}

fn is_python_install(argv: &[String]) -> bool {
    let p = program_name(argv.first().map(|s| s.as_str()).unwrap_or(""));
    if p == "pip" || p == "pip3" {
        return first_command(argv, PIP_VALUE_FLAGS) == Some("install");
    }
    if p == "uv" {
        return matches!(first_command(argv, UV_VALUE_FLAGS), Some("pip" | "sync"))
            && (argv.iter().any(|a| a == "install") || argv.iter().any(|a| a == "sync"));
    }
    if p == "poetry" {
        return matches!(
            first_command(argv, POETRY_VALUE_FLAGS),
            Some("install" | "sync" | "update")
        );
    }
    false
}

fn drop_install_noise(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("Downloading ")
        || t.starts_with("Collecting ")
        || t.contains("━━━━")
        || t.contains("%")
}
