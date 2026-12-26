use super::filter::{
    diagnostic_requested, group_diagnostics, is_error_line, is_warning_line, join_lines,
    prepare_log,
};
use super::match_cmd::{bash_argv, first_command, program_name};
use super::{Compactor, Context, ToolInput};

const NPM_VALUE_FLAGS: &[&str] = &[
    "--prefix",
    "--depth",
    "-w",
    "--workspace",
    "--include",
    "--omit",
    "--userconfig",
    "--cache",
    "--registry",
    "--install-strategy",
];
const PNPM_VALUE_FLAGS: &[&str] = &[
    "-C",
    "--dir",
    "--filter",
    "-F",
    "--depth",
    "--workspace-concurrency",
];
const YARN_VALUE_FLAGS: &[&str] = &["--cwd", "--modules-folder"];
const BUN_VALUE_FLAGS: &[&str] = &["--cwd", "-c", "--config"];

pub struct JsTestCompactor;
pub struct JsBuildCompactor;
pub struct JsInstallCompactor;

impl Compactor for JsTestCompactor {
    fn name(&self) -> &'static str {
        "js_test"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        bash_argv(tool_name, tool_input)
            .map(|argv| is_js_test(&argv))
            .unwrap_or(false)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if diagnostic_requested(&argv) {
            return Ok(raw.to_string());
        }
        Ok(compact_js_test(raw, ctx))
    }
}

impl Compactor for JsBuildCompactor {
    fn name(&self) -> &'static str {
        "js_build"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        bash_argv(tool_name, tool_input)
            .map(|argv| is_js_build(&argv))
            .unwrap_or(false)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if diagnostic_requested(&argv) {
            return Ok(raw.to_string());
        }
        Ok(compact_js_build(raw, ctx))
    }
}

impl Compactor for JsInstallCompactor {
    fn name(&self) -> &'static str {
        "js_install"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        bash_argv(tool_name, tool_input)
            .map(|argv| is_js_install(&argv))
            .unwrap_or(false)
    }

    fn compact(&self, raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        let prepared = prepare_log(raw);
        let mut out = Vec::new();
        for line in prepared.lines() {
            if drop_install_noise(line) && !is_error_line(line) {
                continue;
            }
            if is_error_line(line)
                || is_warning_line(line)
                || line.contains("added ")
                || line.contains("removed ")
                || line.contains("vulnerabilit")
                || line.contains("Packages:")
                || line.contains("Done in")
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

fn prog(argv: &[String]) -> String {
    program_name(argv.first().map(|s| s.as_str()).unwrap_or(""))
}

fn is_js_pkg(name: &str) -> bool {
    matches!(name, "npm" | "pnpm" | "yarn" | "bun")
}

fn js_value_flags(prog: &str) -> &'static [&'static str] {
    match prog {
        "npm" => NPM_VALUE_FLAGS,
        "pnpm" => PNPM_VALUE_FLAGS,
        "yarn" => YARN_VALUE_FLAGS,
        "bun" => BUN_VALUE_FLAGS,
        _ => &[],
    }
}

pub(crate) fn js_subcommand(argv: &[String]) -> Option<&str> {
    first_command(argv, js_value_flags(&prog(argv)))
}

fn is_js_test(argv: &[String]) -> bool {
    let p = prog(argv);
    if matches!(p.as_str(), "jest" | "vitest") {
        return true;
    }
    if !is_js_pkg(&p) {
        return false;
    }
    match js_subcommand(argv) {
        Some("test") => true,
        Some("run") => argv.iter().any(|a| a == "test"),
        _ => false,
    }
}

fn is_js_build(argv: &[String]) -> bool {
    let p = prog(argv);
    if matches!(p.as_str(), "vite" | "webpack" | "turbo" | "nx") {
        return p != "vite" || argv.iter().any(|a| a == "build") || argv.len() == 1;
    }
    if p == "next" || p == "ng" {
        return argv.iter().any(|a| a == "build");
    }
    if !is_js_pkg(&p) {
        return false;
    }
    match js_subcommand(argv) {
        Some("build") => true,
        Some("run") => argv.iter().any(|a| a == "build"),
        _ => false,
    }
}

fn is_js_install(argv: &[String]) -> bool {
    let p = prog(argv);
    if p == "yarn" && argv.len() == 1 {
        return true;
    }
    is_js_pkg(&p) && matches!(js_subcommand(argv), Some("install" | "i" | "add" | "ci"))
}

fn compact_js_test(raw: &str, ctx: &Context) -> String {
    let prepared = prepare_log(raw);
    let fail_cap = ctx.limit(25);
    let mut out = Vec::new();
    let mut failures = 0usize;
    for line in prepared.lines() {
        if line.contains("✓") || line.contains("PASS ") || line.trim().starts_with("✓") {
            continue;
        }
        if line.contains("FAIL") || line.contains("✕") || is_error_line(line) {
            failures += 1;
            if failures <= fail_cap {
                out.push(line.to_string());
            }
            continue;
        }
        if line.contains("Tests:")
            || line.contains("Test Files")
            || line.contains("failed")
            || line.contains("passed")
        {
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

fn compact_js_build(raw: &str, ctx: &Context) -> String {
    let prepared = prepare_log(raw);
    let mut kept = Vec::new();
    for line in prepared.lines() {
        if line.contains("transforming")
            || line.contains("✓ ")
            || line.starts_with("dist/")
            || line.contains("modules transformed")
        {
            if line.starts_with("dist/") || line.contains("built in") || line.contains("error") {
                kept.push(line.to_string());
            }
            continue;
        }
        if is_error_line(line)
            || is_warning_line(line)
            || line.contains("built in")
            || line.contains("Compiled")
            || line.contains("Failed")
            || line.contains("Route")
            || line.contains("gzip:")
        {
            kept.push(line.to_string());
        }
    }
    if kept.is_empty() {
        return group_diagnostics(raw, ctx, 8, 20);
    }
    join_lines(&kept, raw)
}

fn drop_install_noise(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("Progress")
        || t.contains("░░░░")
        || t.contains("████")
        || t.starts_with("npm http")
        || t.contains("reify:")
}
