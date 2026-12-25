use super::filter::{
    diagnostic_requested, is_error_line, is_warning_line, join_lines, prepare_log,
};
use super::match_cmd::bash_argv;
use super::{Compactor, Context, ToolInput};

pub struct MavenCompactor {
    daemon: bool,
}

impl MavenCompactor {
    pub fn mvn() -> Self {
        Self { daemon: false }
    }

    pub fn mvnd() -> Self {
        Self { daemon: true }
    }
}

impl Compactor for MavenCompactor {
    fn name(&self) -> &'static str {
        if self.daemon {
            "mvnd"
        } else {
            "mvn"
        }
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        let Some(argv) = bash_argv(tool_name, tool_input) else {
            return false;
        };
        if self.daemon {
            is_mvnd(&argv)
        } else {
            is_mvn(&argv)
        }
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let argv = bash_argv("Bash", &ctx.tool_input).unwrap_or_default();
        if diagnostic_requested(&argv) || maven_passthrough_goal(&argv) {
            return Ok(raw.to_string());
        }
        Ok(compact_maven_log(raw, ctx, self.daemon, is_quiet(&argv)))
    }
}

fn is_mvn(argv: &[String]) -> bool {
    matches!(
        super::match_cmd::program_name(argv.first().map(|s| s.as_str()).unwrap_or("")),
        name if name == "mvn" || name == "mvnw"
    )
}

fn is_mvnd(argv: &[String]) -> bool {
    super::match_cmd::program_name(argv.first().map(|s| s.as_str()).unwrap_or("")) == "mvnd"
}

fn is_quiet(argv: &[String]) -> bool {
    argv.iter().any(|p| p == "-q" || p == "--quiet")
}

fn maven_passthrough_goal(argv: &[String]) -> bool {
    argv.iter().any(|p| {
        p.contains("help:")
            || p.contains("dependency:tree")
            || p.contains("dependency:list")
            || *p == "help"
    })
}

fn compact_maven_log(raw: &str, ctx: &Context, daemon: bool, quiet: bool) -> String {
    let prepared = prepare_log(raw);
    if quiet {
        return compact_quiet(&prepared, raw);
    }

    let fail_cap = ctx.limit(20);
    let mut out: Vec<String> = Vec::new();
    let mut passing_classes = 0usize;
    let mut failed_classes = 0usize;
    let mut in_fail_block = false;
    let mut fail_kept = 0usize;
    let mut in_reactor = false;

    for line in prepared.lines() {
        let core = strip_mvnd_tag(line, daemon);
        if is_download_noise(core) || is_plugin_banner(core) {
            continue;
        }
        if core.starts_with("[INFO] Running ") {
            in_fail_block = false;
            continue;
        }
        if let Some((failures, errors)) = parse_class_close(core) {
            if failures == 0 && errors == 0 {
                passing_classes += 1;
                in_fail_block = false;
                continue;
            }
            failed_classes += 1;
            in_fail_block = false;
            if fail_kept < fail_cap {
                out.push(line.to_string());
                fail_kept += 1;
            }
            continue;
        }
        if in_fail_block {
            if fail_kept <= fail_cap {
                out.push(line.to_string());
            }
            continue;
        }
        if core.contains("FAILURE!") || core.contains("ERROR!") || is_error_line(core) {
            in_fail_block = true;
            if fail_kept < fail_cap {
                out.push(line.to_string());
            }
            continue;
        }
        if core.contains("Reactor Summary") {
            in_reactor = true;
            out.push(line.to_string());
            continue;
        }
        if in_reactor {
            out.push(line.to_string());
            if core.contains("BUILD SUCCESS") || core.contains("BUILD FAILURE") {
                in_reactor = false;
            }
            continue;
        }
        if keep_maven_line(core) {
            out.push(line.to_string());
        }
    }

    if passing_classes > 0 {
        out.push(format!(
            "... collapsed {} passing test classes",
            passing_classes
        ));
    }
    if failed_classes > fail_cap {
        out.push(format!(
            "... +{} more failing classes",
            failed_classes - fail_cap
        ));
    }
    join_lines(&out, raw)
}

fn compact_quiet(prepared: &str, raw: &str) -> String {
    let mut out = Vec::new();
    for line in prepared.lines() {
        if is_boilerplate(line) {
            continue;
        }
        if is_error_line(line) || is_warning_line(line) || line.contains("BUILD") {
            out.push(line.to_string());
        }
    }
    if out.is_empty() {
        return raw.to_string();
    }
    join_lines(&out, raw)
}

fn keep_maven_line(core: &str) -> bool {
    core.contains("BUILD SUCCESS")
        || core.contains("BUILD FAILURE")
        || core.contains("Reactor Summary")
        || core.starts_with("[INFO] Building ")
        || core.starts_with("[INFO] Total time")
        || core.starts_with("[INFO] Finished at")
        || (core.contains("Tests run:") && !core.contains(" in "))
        || is_error_line(core)
        || is_warning_line(core)
        || core.contains("Failed to execute goal")
}

fn parse_class_close(core: &str) -> Option<(u32, u32)> {
    if !core.contains("Tests run:") || !core.contains(" in ") {
        return None;
    }
    let failures = capture_count(core, "Failures: ")?;
    let errors = capture_count(core, "Errors: ")?;
    Some((failures, errors))
}

fn capture_count(line: &str, key: &str) -> Option<u32> {
    let idx = line.find(key)? + key.len();
    let digits: String = line[idx..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

fn is_download_noise(core: &str) -> bool {
    let t = core.trim();
    t.contains("Downloading from ")
        || t.contains("Downloaded from ")
        || t.starts_with("Progress (")
        || t.contains("Download progress")
}

fn is_plugin_banner(core: &str) -> bool {
    core.starts_with("[INFO] --- ") && core.ends_with(" ---")
}

fn is_boilerplate(line: &str) -> bool {
    line.starts_with("[ERROR] See ")
        || line.starts_with("[ERROR] -> [Help")
        || line.starts_with("[ERROR] To see the full stack trace")
        || line.starts_with("[ERROR] Re-run Maven")
        || line.starts_with("[ERROR] For more information")
        || line.trim() == "[ERROR]"
}

fn strip_mvnd_tag(line: &str, daemon: bool) -> &str {
    if !daemon || !line.starts_with('[') {
        return line;
    }
    if let Some(end) = line.find("] ") {
        let rest = &line[end + 2..];
        if rest.starts_with('[') {
            return rest;
        }
    }
    line
}
