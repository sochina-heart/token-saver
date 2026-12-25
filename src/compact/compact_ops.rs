use super::filter::{cap_lines, is_error_line, join_lines, prepare_log, tail_window};
use super::match_cmd::{bash_argv, first_positional, program_name};
use super::util::cap_head_lines;
use super::{Compactor, Context, ToolInput};

pub struct JournalctlCompactor;
pub struct SystemctlCompactor;
pub struct DockerCompactor;
pub struct PsCompactor;
pub struct LogTailCompactor;

impl Compactor for JournalctlCompactor {
    fn name(&self) -> &'static str {
        "journalctl"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        bash_argv(tool_name, tool_input)
            .map(|argv| {
                program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) == "journalctl"
            })
            .unwrap_or(false)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(tail_window(raw, ctx, 40))
    }
}

impl Compactor for SystemctlCompactor {
    fn name(&self) -> &'static str {
        "systemctl"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) == "systemctl"
            && matches!(first_positional(&argv), Some("status" | "list-units"))
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let prepared = prepare_log(raw);
        let lines: Vec<&str> = prepared.lines().collect();
        Ok(cap_head_lines(&prepared, &lines, ctx.limit(40), "units"))
    }
}

impl Compactor for DockerCompactor {
    fn name(&self) -> &'static str {
        "docker"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        is_docker_like(&argv)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        let sub = docker_sub(&argv);
        match sub.as_str() {
            "logs" => Ok(tail_window(raw, ctx, 40)),
            "build" => Ok(compact_docker_build(raw)),
            _ => Ok(compact_docker_table(raw, ctx)),
        }
    }
}

impl Compactor for PsCompactor {
    fn name(&self) -> &'static str {
        "ps"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        bash_argv(tool_name, tool_input)
            .map(|argv| program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) == "ps")
            .unwrap_or(false)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_docker_table(raw, ctx))
    }
}

impl Compactor for LogTailCompactor {
    fn name(&self) -> &'static str {
        "log_tail"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        if program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) != "tail" {
            return false;
        }
        tail_is_log(&argv)
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        Ok(tail_window(raw, ctx, 40))
    }
}

fn is_docker_like(argv: &[String]) -> bool {
    let p = program_name(argv.first().map(|s| s.as_str()).unwrap_or(""));
    if !matches!(p.as_str(), "docker" | "podman" | "docker-compose") {
        return false;
    }
    matches!(
        docker_sub(argv).as_str(),
        "ps" | "images" | "logs" | "build"
    )
}

fn docker_sub(argv: &[String]) -> String {
    let p = program_name(argv.first().map(|s| s.as_str()).unwrap_or(""));
    if p == "docker-compose" {
        return first_positional(argv).unwrap_or("").to_string();
    }
    if first_positional(argv) == Some("compose") {
        return argv
            .iter()
            .skip(2)
            .find(|a| !a.starts_with('-'))
            .cloned()
            .unwrap_or_default();
    }
    first_positional(argv).unwrap_or("").to_string()
}

fn compact_docker_table(raw: &str, ctx: &Context) -> String {
    let prepared = prepare_log(raw);
    let lines: Vec<String> = prepared.lines().map(|l| l.to_string()).collect();
    if lines.len() <= ctx.limit(30) {
        return raw.to_string();
    }
    let mut kept = Vec::new();
    if let Some(header) = lines.first() {
        kept.push(header.clone());
    }
    kept.extend(cap_lines(&lines[1..], ctx.limit(30), "rows"));
    join_lines(&kept, raw)
}

fn compact_docker_build(raw: &str) -> String {
    let prepared = prepare_log(raw);
    let mut out = Vec::new();
    for line in prepared.lines() {
        if line.contains("Downloading")
            || line.contains("Extracting")
            || line.starts_with('#') && line.contains("DONE")
        {
            continue;
        }
        if is_error_line(line)
            || line.contains("ERROR")
            || line.contains("writing image")
            || line.contains("naming to")
            || line.contains("FAILED")
        {
            out.push(line.to_string());
        }
    }
    if out.is_empty() {
        return raw.to_string();
    }
    join_lines(&out, raw)
}

fn tail_is_log(argv: &[String]) -> bool {
    let mut path = "";
    let mut skip = false;
    for arg in argv.iter().skip(1) {
        if skip {
            skip = false;
            continue;
        }
        if arg == "-n" || arg == "-c" || arg == "--lines" || arg == "--bytes" {
            skip = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        path = arg;
    }
    if path.is_empty() {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".log")
        || lower.contains("/log/")
        || lower.contains("journal")
        || lower.ends_with(".out")
}
