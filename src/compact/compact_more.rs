use super::compact_cargo::cargo_subcommand;
use super::compact_js::js_subcommand;
use super::compact_unified_diff;
use super::filter::{
    cap_lines, diagnostic_requested, group_diagnostics, is_error_line, is_warning_line, join_lines,
    prepare_log, tail_window,
};
use super::match_cmd::{argv_has_flag, bash_argv, first_command, program_name};

const GH_VALUE_FLAGS: &[&str] = &["-R", "--repo", "--hostname"];
const GLAB_VALUE_FLAGS: &[&str] = &["-R", "--repo"];
const DOTNET_VALUE_FLAGS: &[&str] = &[
    "-v",
    "--verbosity",
    "-c",
    "--configuration",
    "-f",
    "--framework",
    "-r",
    "--runtime",
    "-o",
    "--output",
    "--roll-forward",
    "--fx-version",
    "--source",
    "--version-suffix",
    "--arch",
    "--os",
    "-p",
    "--property",
];
const MIX_VALUE_FLAGS: &[&str] = &[
    "-e",
    "--eval",
    "--erl",
    "--sname",
    "--name",
    "--cookie",
    "--cd",
    "--preload-modules",
];
const KUBECTL_VALUE_FLAGS: &[&str] = &[
    "-n",
    "--namespace",
    "-s",
    "--server",
    "--kubeconfig",
    "--context",
    "--cluster",
    "--user",
    "--token",
    "--as",
    "--as-group",
    "--as-uid",
    "-v",
    "--v",
    "--request-timeout",
    "--cache-dir",
    "--certificate-authority",
    "--client-certificate",
    "--client-key",
    "--tls-server-name",
    "--username",
    "--password",
];
use super::util::cap_head_lines;
use super::{Compactor, Context, ToolInput};

pub struct CargoTreeCompactor;
pub struct GhCompactor;
pub struct GlabCompactor;
pub struct CurlCompactor;
pub struct WgetCompactor;
pub struct DfCompactor;
pub struct DuCompactor;
pub struct KubectlCompactor;
pub struct PnpmListCompactor;
pub struct DiffCompactor;
pub struct WcCompactor;
pub struct AstGrepCompactor;
pub struct PlaywrightCompactor;
pub struct UnittestCompactor;
pub struct PhpTestCompactor;
pub struct RspecCompactor;
pub struct CtestCompactor;
pub struct ToxCompactor;
pub struct DotnetCompactor;
pub struct NativeBuildCompactor;
pub struct PrettierCompactor;
pub struct PrismaCompactor;
pub struct TasklistCompactor;
pub struct SbtCompactor;
pub struct MixCompactor;

fn argv_prog(tool_name: &str, tool_input: &ToolInput) -> Option<(Vec<String>, String)> {
    let argv = bash_argv(tool_name, tool_input)?;
    let prog = program_name(argv.first().map(|s| s.as_str()).unwrap_or(""));
    Some((argv, prog))
}

fn diagnostic_or_raw(raw: &str, argv: &[String]) -> Option<String> {
    if diagnostic_requested(argv) {
        Some(raw.to_string())
    } else {
        None
    }
}

impl Compactor for CargoTreeCompactor {
    fn name(&self) -> &'static str {
        "cargo_tree"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) == "cargo"
            && cargo_subcommand(&argv).as_deref() == Some("tree")
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(cap_listing(raw, ctx, 40, "crates"))
    }
}

impl Compactor for GhCompactor {
    fn name(&self) -> &'static str {
        "gh"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some((argv, prog)) = argv_prog(tool_name, tool_input) else {
            return false;
        };
        prog == "gh"
            && matches!(
                first_command(&argv, GH_VALUE_FLAGS),
                Some("pr" | "issue" | "run" | "search")
            )
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if argv_wants_json(&argv, true) {
            return Ok(raw.to_string());
        }
        Ok(compact_cli_view(raw, ctx, 40))
    }
}

impl Compactor for GlabCompactor {
    fn name(&self) -> &'static str {
        "glab"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some((argv, prog)) = argv_prog(tool_name, tool_input) else {
            return false;
        };
        prog == "glab"
            && matches!(
                first_command(&argv, GLAB_VALUE_FLAGS),
                Some("mr" | "ci" | "issue")
            )
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if argv_wants_json(&argv, false) {
            return Ok(raw.to_string());
        }
        Ok(compact_cli_view(raw, ctx, 40))
    }
}

impl Compactor for CurlCompactor {
    fn name(&self) -> &'static str {
        "curl"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "curl")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if curl_wants_headers(&argv) {
            return Ok(raw.to_string());
        }
        Ok(strip_http_headers(raw))
    }
}

impl Compactor for WgetCompactor {
    fn name(&self) -> &'static str {
        "wget"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "wget")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if wget_wants_headers(&argv) {
            return Ok(raw.to_string());
        }
        Ok(compact_wget(raw, ctx))
    }
}

impl Compactor for DfCompactor {
    fn name(&self) -> &'static str {
        "df"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "df")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(cap_table(raw, ctx, 20, "filesystems"))
    }
}

impl Compactor for DuCompactor {
    fn name(&self) -> &'static str {
        "du"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "du")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(cap_listing(raw, ctx, 30, "paths"))
    }
}

impl Compactor for KubectlCompactor {
    fn name(&self) -> &'static str {
        "kubectl"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some((argv, prog)) = argv_prog(tool_name, tool_input) else {
            return false;
        };
        prog == "kubectl"
            && matches!(
                first_command(&argv, KUBECTL_VALUE_FLAGS),
                Some("get" | "logs" | "describe")
            )
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if kubectl_machine_output(&argv) {
            return Ok(raw.to_string());
        }
        match first_command(&argv, KUBECTL_VALUE_FLAGS) {
            Some("logs") => Ok(tail_window(raw, ctx, 40)),
            Some("describe") => Ok(cap_listing(raw, ctx, 60, "lines")),
            _ => Ok(cap_table(raw, ctx, 30, "rows")),
        }
    }
}

impl Compactor for PnpmListCompactor {
    fn name(&self) -> &'static str {
        "pkg_list"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some((argv, prog)) = argv_prog(tool_name, tool_input) else {
            return false;
        };
        matches!(prog.as_str(), "pnpm" | "npm" | "yarn")
            && matches!(js_subcommand(&argv), Some("list" | "ls" | "outdated"))
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(cap_listing(raw, ctx, 40, "packages"))
    }
}

impl Compactor for DiffCompactor {
    fn name(&self) -> &'static str {
        "diff"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "diff")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_unified_diff(raw, ctx))
    }
}

impl Compactor for WcCompactor {
    fn name(&self) -> &'static str {
        "wc"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "wc")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(cap_listing(raw, ctx, 40, "counts"))
    }
}

impl Compactor for AstGrepCompactor {
    fn name(&self) -> &'static str {
        "ast_grep"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "ast-grep")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if argv_wants_json(&argv, false) {
            return Ok(raw.to_string());
        }
        Ok(group_diagnostics(raw, ctx, 8, 20))
    }
}

impl Compactor for PlaywrightCompactor {
    fn name(&self) -> &'static str {
        "playwright"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some((argv, prog)) = argv_prog(tool_name, tool_input) else {
            return false;
        };
        prog == "playwright" && first_command(&argv, &["-c", "--config"]) == Some("test")
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_fail_log(
            raw,
            ctx,
            &["failed", "error", "passed", "flaky"],
        ))
    }
}

impl Compactor for UnittestCompactor {
    fn name(&self) -> &'static str {
        "unittest"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "unittest")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_fail_log(
            raw,
            ctx,
            &["FAIL:", "ERROR:", "OK", "FAILED"],
        ))
    }
}

impl Compactor for PhpTestCompactor {
    fn name(&self) -> &'static str {
        "php_test"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| matches!(prog.as_str(), "phpunit" | "pest"))
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_fail_log(
            raw,
            ctx,
            &["FAIL", "ERROR", "OK (", "Tests:"],
        ))
    }
}

impl Compactor for RspecCompactor {
    fn name(&self) -> &'static str {
        "rspec"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "rspec")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_fail_log(
            raw,
            ctx,
            &["Failures:", "Failed examples", "examples"],
        ))
    }
}

impl Compactor for CtestCompactor {
    fn name(&self) -> &'static str {
        "ctest"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "ctest")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_fail_log(
            raw,
            ctx,
            &["Failed", "tests passed", "tests failed"],
        ))
    }
}

impl Compactor for ToxCompactor {
    fn name(&self) -> &'static str {
        "tox"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "tox")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_fail_log(
            raw,
            ctx,
            &["ERROR", "FAIL", "congratulations", "summary"],
        ))
    }
}

impl Compactor for DotnetCompactor {
    fn name(&self) -> &'static str {
        "dotnet"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some((argv, prog)) = argv_prog(tool_name, tool_input) else {
            return false;
        };
        prog == "dotnet"
            && matches!(
                first_command(&argv, DOTNET_VALUE_FLAGS),
                Some("build" | "test" | "restore")
            )
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if let Some(raw) = diagnostic_or_raw(raw, &argv) {
            return Ok(raw);
        }
        if first_command(&argv, DOTNET_VALUE_FLAGS) == Some("test") {
            return Ok(compact_fail_log(
                raw,
                ctx,
                &["Failed", "Passed!", "Failed!", "error"],
            ));
        }
        Ok(group_diagnostics(raw, ctx, 8, 20))
    }
}

impl Compactor for NativeBuildCompactor {
    fn name(&self) -> &'static str {
        "native_build"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some((argv, prog)) = argv_prog(tool_name, tool_input) else {
            return false;
        };
        prog == "ninja" || (prog == "cmake" && argv.iter().any(|a| a == "--build"))
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if let Some(raw) = diagnostic_or_raw(raw, &argv) {
            return Ok(raw);
        }
        Ok(group_diagnostics(raw, ctx, 8, 20))
    }
}

impl Compactor for PrettierCompactor {
    fn name(&self) -> &'static str {
        "prettier"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "prettier")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(cap_listing(raw, ctx, 40, "files"))
    }
}

impl Compactor for PrismaCompactor {
    fn name(&self) -> &'static str {
        "prisma"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "prisma")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_cli_view(raw, ctx, 40))
    }
}

impl Compactor for TasklistCompactor {
    fn name(&self) -> &'static str {
        "tasklist"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "tasklist")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(cap_table(raw, ctx, 30, "processes"))
    }
}

impl Compactor for SbtCompactor {
    fn name(&self) -> &'static str {
        "sbt"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        argv_prog(tool_name, tool_input)
            .map(|(_, prog)| prog == "sbt")
            .unwrap_or(false)
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_fail_log(raw, ctx, &["error", "failed", "success"]))
    }
}

impl Compactor for MixCompactor {
    fn name(&self) -> &'static str {
        "mix"
    }
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some((argv, prog)) = argv_prog(tool_name, tool_input) else {
            return false;
        };
        prog == "mix"
            && matches!(
                first_command(&argv, MIX_VALUE_FLAGS),
                Some("compile" | "test")
            )
    }
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if diagnostic_requested(&argv) {
            return Ok(raw.to_string());
        }
        Ok(group_diagnostics(raw, ctx, 8, 20))
    }
}

fn cap_listing(raw: &str, ctx: &Context, default_keep: usize, label: &str) -> String {
    let prepared = prepare_log(raw);
    let lines: Vec<&str> = prepared.lines().filter(|l| !l.trim().is_empty()).collect();
    let keep = ctx.limit(default_keep);
    if lines.len() <= keep {
        return keep_short(prepared, raw);
    }
    cap_head_lines(raw, &lines, keep, label)
}

fn cap_table(raw: &str, ctx: &Context, default_keep: usize, label: &str) -> String {
    let prepared = prepare_log(raw);
    let lines: Vec<String> = prepared
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.to_string())
        .collect();
    if lines.len() <= ctx.limit(default_keep) + 1 {
        return keep_short(prepared, raw);
    }
    let mut kept = Vec::new();
    if let Some(header) = lines.first() {
        kept.push(header.clone());
    }
    kept.extend(cap_lines(&lines[1..], ctx.limit(default_keep), label));
    join_lines(&kept, raw)
}

fn compact_cli_view(raw: &str, ctx: &Context, default_keep: usize) -> String {
    let prepared = prepare_log(raw);
    let mut out = Vec::new();
    for line in prepared.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed
            .chars()
            .all(|c| matches!(c, '-' | '=' | '_' | '─' | '│' | '┌' | '┐' | '└' | '┘'))
        {
            continue;
        }
        out.push(line.to_string());
    }
    if out.len() > ctx.limit(default_keep) {
        let keep = ctx.limit(default_keep);
        let omitted = out.len() - keep;
        out.truncate(keep);
        out.push(format!("... +{} more lines", omitted));
    }
    if out.is_empty() {
        return raw.to_string();
    }
    join_lines(&out, raw)
}

fn compact_fail_log(raw: &str, ctx: &Context, summary_needles: &[&str]) -> String {
    let prepared = prepare_log(raw);
    let fail_cap = ctx.limit(30);
    let mut out = Vec::new();
    let mut kept_fail = 0usize;
    let mut in_fail = false;
    for line in prepared.lines() {
        let summary = summary_needles
            .iter()
            .any(|n| line.to_ascii_lowercase().contains(&n.to_ascii_lowercase()));
        if is_error_line(line) || is_warning_line(line) || line.contains("FAIL") {
            in_fail = true;
            kept_fail += 1;
            if kept_fail <= fail_cap {
                out.push(line.to_string());
            }
            continue;
        }
        if in_fail {
            if kept_fail <= fail_cap {
                out.push(line.to_string());
            }
            if summary {
                in_fail = false;
            }
            continue;
        }
        if summary {
            out.push(line.to_string());
        }
    }
    if kept_fail > fail_cap {
        out.push(format!("... +{} more failures", kept_fail - fail_cap));
    }
    if out.is_empty() {
        return raw.to_string();
    }
    join_lines(&out, raw)
}

fn argv_wants_json(argv: &[String], jq: bool) -> bool {
    let mut i = 0;
    while i < argv.len() {
        let arg = argv[i].as_str();
        if arg == "--json"
            || arg.starts_with("--json=")
            || arg == "--output=json"
            || (jq && (arg == "--jq" || arg.starts_with("--jq=")))
        {
            return true;
        }
        if (arg == "--output" || arg == "-o")
            && argv.get(i + 1).map(|v| v == "json").unwrap_or(false)
        {
            return true;
        }
        i += 1;
    }
    false
}

fn curl_wants_headers(argv: &[String]) -> bool {
    argv.iter().any(|a| {
        matches!(
            a.as_str(),
            "-I" | "--head" | "-i" | "--include" | "-D" | "--dump-header" | "-v" | "--verbose"
        ) || a.starts_with("--dump-header=")
            || short_cluster_has(a, &['I', 'i', 'v', 'D'])
    })
}

fn wget_wants_headers(argv: &[String]) -> bool {
    argv_has_flag(argv, &["-S", "--server-response"])
        || argv.iter().any(|a| short_cluster_has(a, &['S']))
}

fn short_cluster_has(arg: &str, flags: &[char]) -> bool {
    if !arg.starts_with('-') || arg.starts_with("--") || arg.len() < 3 {
        return false;
    }
    let body = &arg[1..];
    if !body.chars().all(|c| c.is_ascii_alphabetic()) {
        return flags.contains(&'D') && body.starts_with('D');
    }
    body.chars().any(|c| flags.contains(&c))
}

fn kubectl_machine_output(argv: &[String]) -> bool {
    let Some(fmt) = kubectl_output_format(argv) else {
        return false;
    };
    let kind = fmt.split(['=', ' ']).next().unwrap_or(fmt.as_str());
    matches!(
        kind,
        "json" | "yaml" | "name" | "jsonpath" | "jsonpath-as-json" | "jsonpath-file"
    ) || kind.starts_with("jsonpath")
        || kind.starts_with("go-template")
        || kind.starts_with("custom-columns")
}

fn kubectl_output_format(argv: &[String]) -> Option<String> {
    let mut i = 0;
    while i < argv.len() {
        let arg = argv[i].as_str();
        if arg == "-o" || arg == "--output" {
            return argv.get(i + 1).cloned();
        }
        if let Some(rest) = arg.strip_prefix("--output=") {
            return Some(rest.to_string());
        }
        if let Some(rest) = arg.strip_prefix("-o") {
            if !rest.is_empty() {
                return Some(rest.strip_prefix('=').unwrap_or(rest).to_string());
            }
        }
        i += 1;
    }
    None
}

fn strip_http_headers(raw: &str) -> String {
    let prepared = prepare_log(raw);
    if !(prepared.starts_with("HTTP/") || prepared.contains("\nHTTP/")) {
        return raw.to_string();
    }
    let body = split_http_body(&prepared).unwrap_or(prepared.as_str());
    if body.len() >= raw.len() {
        raw.to_string()
    } else {
        body.to_string()
    }
}

fn split_http_body(raw: &str) -> Option<&str> {
    raw.split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
        .map(|(_, body)| body)
}

fn compact_wget(raw: &str, ctx: &Context) -> String {
    let prepared = prepare_log(raw);
    let mut out = Vec::new();
    for line in prepared.lines() {
        if line.contains('%')
            && (line.contains("K") || line.contains("M") || line.contains("saved"))
        {
            continue;
        }
        if is_error_line(line)
            || line.contains("saved")
            || line.contains("ERROR")
            || line.starts_with("HTTP/")
        {
            out.push(line.to_string());
        }
    }
    if out.is_empty() {
        return cap_listing(raw, ctx, 20, "lines");
    }
    join_lines(&out, raw)
}

fn keep_short(prepared: String, raw: &str) -> String {
    if prepared.len() < raw.len() {
        prepared
    } else {
        raw.to_string()
    }
}
