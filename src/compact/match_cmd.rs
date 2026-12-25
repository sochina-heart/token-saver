use super::util::is_digits;
use super::ToolInput;

/// MatchCommand checks if a bash command string matches the given program and subcommand.
pub fn match_command(cmd: &str, program: &str, subcommand: &str) -> bool {
    let mut cmd = cmd.trim();
    if cmd.is_empty() {
        return false;
    }

    let mut rightmost_idx: isize = -1;
    let mut rightmost_sep = "";
    for sep in ["&&", ";"] {
        if let Some(i) = cmd.rfind(sep) {
            if (i as isize) > rightmost_idx {
                rightmost_idx = i as isize;
                rightmost_sep = sep;
            }
        }
    }
    if rightmost_idx >= 0 {
        cmd = cmd[rightmost_idx as usize + rightmost_sep.len()..].trim();
    }

    let producer_owned: String;
    if cmd.contains('|') {
        let stages = split_pipeline(cmd);
        let mut producer = stages[0].trim().to_string();
        for stage in stages.iter().skip(1) {
            let parts = shell_split(stage);
            if parts.is_empty() {
                continue;
            }
            if strip_prog_path(&parts[0]) == "xargs" {
                producer = unwrap_xargs(stage);
            }
        }
        producer_owned = producer;
        cmd = producer_owned.as_str();
    }

    let mut parts = shell_split(cmd);
    let mut start = 0;
    while start < parts.len() && parts[start].contains('=') && !parts[start].starts_with('-') {
        start += 1;
    }
    if start > 0 {
        parts = parts[start..].to_vec();
    }

    if parts.is_empty() {
        return false;
    }

    let prog = strip_prog_path(&parts[0]);
    if prog != program {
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

fn strip_prog_path(prog: &str) -> &str {
    match prog.rfind('/') {
        Some(idx) => &prog[idx + 1..],
        None => prog,
    }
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

fn xargs_value_flag(p: &str) -> bool {
    matches!(
        p,
        "-I" | "-J"
            | "-L"
            | "-n"
            | "-P"
            | "-d"
            | "-E"
            | "-s"
            | "-a"
            | "--max-args"
            | "--max-procs"
            | "--delimiter"
            | "--max-chars"
            | "--replace"
            | "--arg-file"
            | "--max-lines"
            | "--eof"
            | "--process-slot-var"
    )
}

fn unwrap_xargs(stage: &str) -> String {
    let parts = shell_split(stage);
    if parts.is_empty() || strip_prog_path(&parts[0]) != "xargs" {
        return stage.to_string();
    }
    let mut i = 1;
    while i < parts.len() {
        let p = &parts[i];
        if !p.starts_with('-') {
            break;
        }
        if p.contains('=') {
            i += 1;
            continue;
        }
        if xargs_value_flag(p) {
            i += 2;
            continue;
        }
        i += 1;
    }
    if i >= parts.len() {
        return stage.to_string();
    }
    parts[i..].join(" ")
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
