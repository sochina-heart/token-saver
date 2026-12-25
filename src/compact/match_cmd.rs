use super::util::is_digits;
use super::ToolInput;

/// Match a bash command against a program and optional subcommand.
///
/// Only a single producer is accepted. Allowed prefixes are environment
/// assignments, repeated `cd <dir> &&`, and `rtk`. Remaining `;` / `&&` / `||`
/// reject the match. Pipes are accepted only when later stages are `head`,
/// `tail`, or `grep`/`rg` narrowing.
pub fn match_command(cmd: &str, program: &str, subcommand: &str) -> bool {
    let Some(parts) = invocation_argv(cmd) else {
        return false;
    };
    if parts.is_empty() {
        return false;
    }
    if program_name(&parts[0]) != program_name(program) {
        return false;
    }
    if subcommand.is_empty() {
        return true;
    }

    let mut skip_next = false;
    for p in parts.iter().skip(1) {
        if skip_next {
            skip_next = false;
            continue;
        }
        if p.starts_with('-') {
            if p.contains('=') {
                continue;
            }
            if flag_consumes_arg(p) {
                skip_next = true;
            }
            continue;
        }
        return p == subcommand;
    }

    false
}

/// Argv of the single producer after prefixes and launcher unwrapping.
pub fn invocation_argv(cmd: &str) -> Option<Vec<String>> {
    let producer = producer_command(cmd)?;
    let mut parts = shell_split(&producer);
    parts = strip_env_prefix(parts);
    if parts.is_empty() {
        return None;
    }
    Some(unwrap_launchers(parts))
}

/// The single producer command string, or `None` when the command is compound.
pub fn producer_command(cmd: &str) -> Option<String> {
    let mut cmd = cmd.trim().to_string();
    if cmd.is_empty() {
        return None;
    }

    loop {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(rest) = strip_cd_prefix(trimmed) {
            cmd = rest;
            continue;
        }
        let parts = strip_env_prefix(shell_split(trimmed));
        if parts
            .first()
            .map(|p| program_name(p) == "rtk")
            .unwrap_or(false)
        {
            if parts.len() == 1 {
                return None;
            }
            cmd = parts[1..].join(" ");
            continue;
        }
        cmd = trimmed.to_string();
        break;
    }

    if has_top_level_compound(&cmd) {
        return None;
    }

    if cmd.contains('|') {
        let stages = split_pipeline(&cmd);
        if stages.is_empty() {
            return None;
        }
        for stage in stages.iter().skip(1) {
            if !is_narrowing_stage(stage) {
                return None;
            }
        }
        let producer = stages[0].trim();
        if producer.is_empty() || has_top_level_compound(producer) {
            return None;
        }
        return Some(producer.to_string());
    }

    Some(cmd)
}

pub fn program_name(prog: &str) -> String {
    let base = strip_prog_path(prog);
    let lower = base.to_ascii_lowercase();
    for suffix in [".cmd", ".bat", ".exe"] {
        if let Some(stripped) = lower.strip_suffix(suffix) {
            return stripped.to_string();
        }
    }
    lower
}

fn flag_consumes_arg(p: &str) -> bool {
    matches!(
        p,
        "-C" | "-c"
            | "--git-dir"
            | "--work-tree"
            | "--exec-path"
            | "--namespace"
            | "--super-prefix"
            | "--config-env"
    )
}

pub fn strip_prog_path(prog: &str) -> &str {
    match prog.rfind('/') {
        Some(idx) => &prog[idx + 1..],
        None => match prog.rfind('\\') {
            Some(idx) => &prog[idx + 1..],
            None => prog,
        },
    }
}

fn strip_env_prefix(mut parts: Vec<String>) -> Vec<String> {
    let mut start = 0;
    while start < parts.len() && parts[start].contains('=') && !parts[start].starts_with('-') {
        start += 1;
    }
    if start > 0 {
        parts = parts[start..].to_vec();
    }
    parts
}

fn strip_cd_prefix(cmd: &str) -> Option<String> {
    let parts = shell_split(cmd);
    if parts.len() < 2 || program_name(&parts[0]) != "cd" {
        return None;
    }
    let idx = find_top_level_sep(cmd, "&&")?;
    let prefix = cmd[..idx].trim();
    let prefix_parts = shell_split(prefix);
    if prefix_parts.len() < 2 || program_name(&prefix_parts[0]) != "cd" {
        return None;
    }
    Some(cmd[idx + 2..].trim().to_string())
}

fn unwrap_launchers(mut parts: Vec<String>) -> Vec<String> {
    loop {
        if parts.is_empty() {
            return parts;
        }
        let prog = program_name(&parts[0]);
        if prog == "rtk" && parts.len() > 1 {
            parts = parts[1..].to_vec();
            continue;
        }
        if (prog == "python" || prog == "python3") && parts.len() >= 3 && parts[1] == "-m" {
            parts = parts[2..].to_vec();
            continue;
        }
        if prog == "uv" && parts.len() >= 3 && parts[1] == "run" {
            parts = parts[2..].to_vec();
            continue;
        }
        if (prog == "npx" || prog == "bunx") && parts.len() > 1 {
            parts = skip_launcher_flags(&parts[1..]);
            continue;
        }
        if (prog == "pnpm" || prog == "npm" || prog == "yarn")
            && parts.len() >= 3
            && parts[1] == "exec"
        {
            parts = skip_launcher_flags(&parts[2..]);
            continue;
        }
        break;
    }
    parts
}

fn skip_launcher_flags(parts: &[String]) -> Vec<String> {
    let mut i = 0;
    while i < parts.len() && parts[i].starts_with('-') {
        i += 1;
    }
    parts[i..].to_vec()
}

fn is_narrowing_stage(stage: &str) -> bool {
    let parts = strip_env_prefix(shell_split(stage));
    if parts.is_empty() {
        return false;
    }
    matches!(
        program_name(&parts[0]).as_str(),
        "head" | "tail" | "grep" | "rg"
    )
}

fn has_top_level_compound(cmd: &str) -> bool {
    find_top_level_sep(cmd, "&&").is_some()
        || find_top_level_sep(cmd, "||").is_some()
        || find_top_level_sep(cmd, ";").is_some()
        || find_top_level_newline(cmd)
}

fn find_top_level_newline(cmd: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for r in cmd.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if r == '\\' && !in_single {
            escaped = true;
            continue;
        }
        if r == '\'' && !in_double {
            in_single = !in_single;
            continue;
        }
        if r == '"' && !in_single {
            in_double = !in_double;
            continue;
        }
        if !in_single && !in_double && r == '\n' {
            return true;
        }
    }
    false
}

fn find_top_level_sep(cmd: &str, sep: &str) -> Option<usize> {
    let chars: Vec<char> = cmd.chars().collect();
    let sep_chars: Vec<char> = sep.chars().collect();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut i = 0;
    while i < chars.len() {
        let r = chars[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if r == '\\' && !in_single {
            escaped = true;
            i += 1;
            continue;
        }
        if r == '\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if r == '"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double && chars[i..].starts_with(&sep_chars) {
            if sep == "|" && i + 1 < chars.len() && chars[i + 1] == '|' {
                i += 2;
                continue;
            }
            return Some(byte_index(cmd, i));
        }
        i += 1;
    }
    None
}

fn byte_index(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

fn split_pipeline(cmd: &str) -> Vec<String> {
    let mut stages = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let r = chars[i];
        if escaped {
            cur.push(r);
            escaped = false;
            i += 1;
            continue;
        }
        if r == '\\' && !in_single {
            escaped = true;
            cur.push(r);
        } else if r == '\'' && !in_double {
            in_single = !in_single;
            cur.push(r);
        } else if r == '"' && !in_single {
            in_double = !in_double;
            cur.push(r);
        } else if r == '|' && !in_single && !in_double {
            if i + 1 < chars.len() && chars[i + 1] == '|' {
                cur.push(r);
                cur.push(r);
                i += 2;
                continue;
            }
            stages.push(std::mem::take(&mut cur));
        } else {
            cur.push(r);
        }
        i += 1;
    }
    if !cur.is_empty() {
        stages.push(cur);
    }
    stages
}

pub fn shell_split(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for r in s.chars() {
        if escaped {
            current.push(r);
            escaped = false;
            continue;
        }
        if r == '\\' && !in_single {
            escaped = true;
        } else if r == '\'' && !in_double {
            in_single = !in_single;
        } else if r == '"' && !in_single {
            in_double = !in_double;
        } else if r == ' ' || r == '\t' {
            if in_single || in_double {
                current.push(r);
            } else if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
        } else {
            current.push(r);
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

pub fn contains_flag(cmd: &str, flag: &str) -> bool {
    shell_split(cmd).iter().any(|p| p == flag)
}

/// Extract a non-negative integer limit from git log/reflog flags.
pub fn explicit_log_limit(cmd: &str) -> usize {
    let parts = shell_split(cmd);
    for (i, p) in parts.iter().enumerate() {
        let parse_pos = |s: &str| -> Option<usize> {
            s.parse::<i64>().ok().filter(|n| *n > 0).map(|n| n as usize)
        };
        if p == "-n" || p == "--max-count" {
            if i + 1 < parts.len() {
                if let Some(n) = parse_pos(&parts[i + 1]) {
                    return n;
                }
            }
        } else if let Some(rest) = p.strip_prefix("--max-count=") {
            if let Some(n) = parse_pos(rest) {
                return n;
            }
        } else if let Some(rest) = p.strip_prefix("-n") {
            if let Some(n) = parse_pos(rest) {
                return n;
            }
        } else if p.starts_with('-') && p.len() > 1 && p.as_bytes()[1].is_ascii_digit() {
            if let Some(n) = parse_pos(&p[1..]) {
                return n;
            }
        }
    }
    0
}

pub fn is_numeric(s: &str) -> bool {
    is_digits(s)
}

pub fn extract_command_str<'a>(tool_input: &'a ToolInput) -> &'a str {
    tool_input
        .get("command")
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

pub fn bash_argv(tool_name: &str, tool_input: &ToolInput) -> Option<Vec<String>> {
    if tool_name != "Bash" {
        return None;
    }
    invocation_argv(extract_command_str(tool_input))
}

pub fn argv_has_flag(argv: &[String], flags: &[&str]) -> bool {
    argv.iter().any(|p| flags.iter().any(|f| p == f))
}

pub fn first_positional(argv: &[String]) -> Option<&str> {
    argv.iter()
        .skip(1)
        .find(|p| !p.starts_with('-'))
        .map(|s| s.as_str())
}
