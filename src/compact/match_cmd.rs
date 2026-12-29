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

/// True when cd/var/for unwrapping reveals an `rtk` producer.
pub fn unwraps_to_rtk(cmd: &str) -> bool {
    let mut cur = cmd.trim().to_string();
    loop {
        if invokes_rtk(&cur) {
            return true;
        }
        let trimmed = cur.trim();
        if let Some(rest) = strip_cd_prefix(trimmed) {
            cur = rest;
            continue;
        }
        if let Some(rest) = strip_var_indirect(trimmed) {
            cur = rest;
            continue;
        }
        if let Some(rest) = strip_simple_for(trimmed) {
            cur = rest;
            continue;
        }
        return invokes_rtk(trimmed);
    }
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
        if let Some(rest) = strip_var_indirect(trimmed) {
            cmd = rest;
            continue;
        }
        if let Some(rest) = strip_simple_for(trimmed) {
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

/// True when a command segment invokes `rtk` after `cd`/env prefixes.
pub fn invokes_rtk(cmd: &str) -> bool {
    let mut cur = cmd.trim().to_string();
    loop {
        let trimmed = cur.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(rest) = strip_cd_prefix(trimmed) {
            cur = rest;
            continue;
        }
        let parts = strip_env_prefix(shell_split(trimmed));
        return parts
            .first()
            .map(|p| program_name(p) == "rtk")
            .unwrap_or(false);
    }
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

pub fn strip_cd_prefixes(cmd: &str) -> String {
    let mut cur = cmd.trim().to_string();
    while let Some(rest) = strip_cd_prefix(&cur) {
        if rest == cur {
            break;
        }
        cur = rest;
    }
    cur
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
        if is_python_interpreter(&prog) && parts.len() >= 3 && parts[1] == "-m" {
            parts = parts[2..].to_vec();
            continue;
        }
        if prog == "uv" {
            if let Some(rest) = peel_uv_run(&parts) {
                parts = rest;
                continue;
            }
        }
        if prog == "poetry" {
            if let Some(rest) = peel_poetry_run(&parts) {
                parts = rest;
                continue;
            }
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
        if is_php_interpreter(&prog) {
            if let Some(rest) = peel_php_test_tool(&parts) {
                parts = rest;
                continue;
            }
        }
        if prog == "timeout" || prog == "gtimeout" {
            if let Some(rest) = peel_timeout(&parts) {
                parts = rest;
                continue;
            }
        }
        if prog == "sudo" {
            if let Some(rest) = peel_sudo(&parts) {
                parts = rest;
                continue;
            }
        }
        if prog == "env" {
            if let Some(rest) = peel_env(&parts) {
                parts = rest;
                continue;
            }
        }
        if prog == "nice" {
            if let Some(rest) = peel_nice(&parts) {
                parts = rest;
                continue;
            }
        }
        if prog == "nohup" {
            if let Some(rest) = peel_nohup(&parts) {
                parts = rest;
                continue;
            }
        }
        break;
    }
    parts
}

fn peel_nice(parts: &[String]) -> Option<Vec<String>> {
    let mut i = 1;
    while i < parts.len() {
        let p = parts[i].as_str();
        if p == "--" {
            i += 1;
            break;
        }
        if p == "-n" || p == "--adjustment" {
            i += 2;
            continue;
        }
        if p.starts_with("--adjustment=") {
            i += 1;
            continue;
        }
        if p.starts_with('-') && p != "-" && p[1..].chars().all(|c| c.is_ascii_digit() || c == 'n')
        {
            i += 1;
            continue;
        }
        break;
    }
    if i >= parts.len() {
        return None;
    }
    Some(parts[i..].to_vec())
}

fn peel_nohup(parts: &[String]) -> Option<Vec<String>> {
    let mut i = 1;
    if i < parts.len() && parts[i] == "--" {
        i += 1;
    }
    if i >= parts.len() {
        return None;
    }
    Some(parts[i..].to_vec())
}

fn strip_var_indirect(cmd: &str) -> Option<String> {
    let parts = shell_split(cmd);
    if parts.len() < 4 {
        return None;
    }
    let assign = parts[0].as_str();
    let (name, value) = assign.split_once('=')?;
    if !is_shell_ident(name) || !is_plain_command_word(value) {
        return None;
    }
    if parts[1] != "&&" && parts[1] != ";" {
        return None;
    }
    if !is_var_ref(&parts[2], name) {
        return None;
    }
    let mut out = value.to_string();
    for arg in parts.iter().skip(3) {
        out.push(' ');
        out.push_str(arg);
    }
    Some(out)
}

fn strip_simple_for(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim();
    let rest = trimmed.strip_prefix("for ")?;
    let (before_do, after_do) = split_once_keyword(rest, "do")?;
    if !before_do.contains(" in ") {
        return None;
    }
    let body = strip_trailing_done(after_do)?;
    let body = body.trim().trim_end_matches(';').trim();
    if body.is_empty() || has_top_level_compound(body) {
        return None;
    }
    Some(body.to_string())
}

fn split_once_keyword<'a>(text: &'a str, keyword: &str) -> Option<(&'a str, &'a str)> {
    let needle = format!(" {keyword} ");
    if let Some(idx) = text.find(&needle) {
        return Some((&text[..idx], &text[idx + needle.len()..]));
    }
    let needle = format!("; {keyword} ");
    if let Some(idx) = text.find(&needle) {
        return Some((&text[..idx], &text[idx + needle.len()..]));
    }
    let needle = format!("\n{keyword} ");
    if let Some(idx) = text.find(&needle) {
        return Some((&text[..idx], &text[idx + needle.len()..]));
    }
    None
}

fn strip_trailing_done(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    trimmed
        .strip_suffix("done")
        .map(|s| s.trim_end_matches(';').trim_end())
}

fn is_shell_ident(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_plain_command_word(value: &str) -> bool {
    !value.is_empty()
        && !value.contains('$')
        && !value.contains('`')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/'))
}

fn is_var_ref(token: &str, name: &str) -> bool {
    token == format!("${name}") || token == format!("${{{name}}}")
}

fn peel_timeout(parts: &[String]) -> Option<Vec<String>> {
    let mut i = 1;
    while i < parts.len() {
        let p = parts[i].as_str();
        if p == "--" {
            i += 1;
            break;
        }
        if p.starts_with('-') && p != "-" {
            if p.contains('=') {
                i += 1;
                continue;
            }
            if matches!(p, "-k" | "--kill-after" | "-s" | "--signal") {
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        break;
    }
    // timeout DURATION COMMAND
    if i >= parts.len() {
        return None;
    }
    i += 1;
    if i >= parts.len() {
        return None;
    }
    Some(parts[i..].to_vec())
}

fn peel_sudo(parts: &[String]) -> Option<Vec<String>> {
    const VALUE_FLAGS: &[&str] = &[
        "-u",
        "--user",
        "-g",
        "--group",
        "-C",
        "--close-from",
        "-D",
        "--chdir",
        "-h",
        "--host",
        "-p",
        "--prompt",
        "-R",
        "--chroot",
        "-r",
        "--role",
        "-t",
        "--type",
        "-T",
        "--command-timeout",
        "-U",
        "--other-user",
    ];
    peel_prefixed_command(parts, VALUE_FLAGS, false)
}

fn peel_env(parts: &[String]) -> Option<Vec<String>> {
    const VALUE_FLAGS: &[&str] = &["-u", "--unset", "-C", "--chdir", "-S", "--split-string"];
    peel_prefixed_command(parts, VALUE_FLAGS, true)
}

fn peel_prefixed_command(
    parts: &[String],
    value_flags: &[&str],
    skip_assignments: bool,
) -> Option<Vec<String>> {
    let mut i = 1;
    while i < parts.len() {
        let p = parts[i].as_str();
        if p == "--" {
            i += 1;
            break;
        }
        if skip_assignments && p.contains('=') && !p.starts_with('-') {
            i += 1;
            continue;
        }
        if p.starts_with('-') && p != "-" {
            if p.contains('=') {
                i += 1;
                continue;
            }
            if value_flags.contains(&p) {
                i += 2;
                continue;
            }
            if !p.starts_with("--") && p.len() > 2 {
                let short = &p[..2];
                if value_flags.contains(&short) {
                    i += 1;
                    continue;
                }
            }
            i += 1;
            continue;
        }
        break;
    }
    if i >= parts.len() {
        return None;
    }
    Some(parts[i..].to_vec())
}

fn skip_launcher_flags(parts: &[String]) -> Vec<String> {
    let mut i = 0;
    while i < parts.len() && parts[i].starts_with('-') {
        i += 1;
    }
    parts[i..].to_vec()
}

fn is_python_interpreter(prog: &str) -> bool {
    if prog == "python" || prog == "python3" {
        return true;
    }
    prog.strip_prefix("python").is_some_and(|rest| {
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '.')
    })
}

const UV_GLOBAL_VALUE_FLAGS: &[&str] = &[
    "--directory",
    "--project",
    "--cache-dir",
    "--config-file",
    "--python",
    "--color",
    "--allow-insecure-host",
];
const UV_RUN_VALUE_FLAGS: &[&str] = &[
    "--extra",
    "--no-extra",
    "--group",
    "--no-group",
    "--only-group",
    "--env-file",
    "-w",
    "--with",
    "--with-editable",
    "--with-requirements",
    "--package",
    "--python-platform",
    "--index",
    "--default-index",
    "-i",
    "--index-url",
    "--extra-index-url",
    "-f",
    "--find-links",
    "--index-strategy",
    "--keyring-provider",
    "-P",
    "--upgrade-package",
    "--resolution",
    "--prerelease",
    "--fork-strategy",
    "--exclude-newer",
    "--exclude-newer-package",
    "--no-sources-package",
    "--reinstall-package",
    "--link-mode",
    "-C",
    "--config-setting",
    "--config-settings-package",
    "--no-build-isolation-package",
    "--no-build-package",
    "--no-binary-package",
    "--cache-dir",
    "--refresh-package",
    "-p",
    "--python",
    "--directory",
    "--project",
    "--config-file",
    "--color",
    "--allow-insecure-host",
];
const POETRY_GLOBAL_VALUE_FLAGS: &[&str] = &["-C", "--directory"];

fn peel_uv_run(parts: &[String]) -> Option<Vec<String>> {
    let mut i = skip_flag_tokens(parts, 1, UV_GLOBAL_VALUE_FLAGS);
    if parts.get(i).map(|s| s.as_str()) != Some("run") {
        return None;
    }
    i += 1;
    i = skip_uv_run_flags(parts, i);
    if i >= parts.len() {
        return None;
    }
    Some(parts[i..].to_vec())
}

fn peel_poetry_run(parts: &[String]) -> Option<Vec<String>> {
    let mut i = skip_flag_tokens(parts, 1, POETRY_GLOBAL_VALUE_FLAGS);
    if parts.get(i).map(|s| s.as_str()) != Some("run") {
        return None;
    }
    i += 1;
    i = skip_flag_tokens(parts, i, &[]);
    if i >= parts.len() {
        return None;
    }
    Some(parts[i..].to_vec())
}

fn skip_uv_run_flags(parts: &[String], mut i: usize) -> usize {
    while i < parts.len() {
        let p = parts[i].as_str();
        if p == "--" {
            return i + 1;
        }
        if p == "-m" || p == "--module" {
            return i + 1;
        }
        if p.starts_with('-') && p != "-" {
            i = skip_one_flag(parts, i, UV_RUN_VALUE_FLAGS);
            continue;
        }
        break;
    }
    i
}

fn skip_flag_tokens(parts: &[String], mut i: usize, value_flags: &[&str]) -> usize {
    while i < parts.len() {
        let p = parts[i].as_str();
        if p == "--" {
            return i + 1;
        }
        if p.starts_with('-') && p != "-" {
            i = skip_one_flag(parts, i, value_flags);
            continue;
        }
        break;
    }
    i
}

fn skip_one_flag(parts: &[String], i: usize, value_flags: &[&str]) -> usize {
    let p = parts[i].as_str();
    if p.contains('=') {
        return i + 1;
    }
    if value_flags.contains(&p) {
        return (i + 2).min(parts.len());
    }
    if !p.starts_with("--") && p.len() > 2 {
        let short = &p[..2];
        if value_flags.contains(&short) {
            return i + 1;
        }
    }
    i + 1
}

/// True when the command argv contains one of the exact flags, including `--flag=value`.
pub fn cmd_has_any_flag(cmd: &str, flags: &[&str]) -> bool {
    let parts = invocation_argv(cmd).unwrap_or_else(|| shell_split(cmd));
    parts.iter().any(|part| {
        flags
            .iter()
            .any(|flag| part == flag || part.starts_with(&format!("{flag}=")))
    })
}

fn is_php_interpreter(prog: &str) -> bool {
    prog == "php"
        || prog.strip_prefix("php").is_some_and(|rest| {
            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '.')
        })
}

fn peel_php_test_tool(parts: &[String]) -> Option<Vec<String>> {
    let mut i = 1;
    while i < parts.len() {
        let p = parts[i].as_str();
        if p == "--" {
            i += 1;
            break;
        }
        if p.starts_with('-') && p != "-" {
            if php_runs_inline_code(p) {
                return None;
            }
            if p.contains('=') || (p.starts_with("-d") && p.len() > 2) {
                i += 1;
                continue;
            }
            if p == "-f" {
                let script = parts.get(i + 1)?;
                return is_php_test_tool(script).then(|| parts[i + 1..].to_vec());
            }
            if matches!(p, "-c" | "-d") {
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        return is_php_test_tool(p).then(|| parts[i..].to_vec());
    }
    parts.get(i).filter(|p| is_php_test_tool(p))?;
    Some(parts[i..].to_vec())
}

fn php_runs_inline_code(flag: &str) -> bool {
    matches!(flag, "-r" | "-R" | "-B" | "-F" | "-E") || flag.starts_with("-r") && flag.len() > 2
}

fn is_php_test_tool(path: &str) -> bool {
    matches!(program_name(path).as_str(), "phpunit" | "pest")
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

pub fn extract_command_str(tool_input: &ToolInput) -> &str {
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

/// First subcommand after global flags. `value_flags` lists flags that consume the next argument.
pub fn first_command<'a>(argv: &'a [String], value_flags: &[&str]) -> Option<&'a str> {
    let mut i = 1;
    while i < argv.len() {
        let p = argv[i].as_str();
        if p == "--" {
            return argv.get(i + 1).map(|s| s.as_str());
        }
        if p.starts_with('-') && p != "-" {
            if p.contains('=') {
                i += 1;
                continue;
            }
            if flag_takes_value(p, value_flags) {
                i += 2;
                continue;
            }
            if !p.starts_with("--") && p.len() > 2 {
                let short = &p[..2];
                if value_flags.contains(&short) {
                    i += 1;
                    continue;
                }
            }
            i += 1;
            continue;
        }
        return Some(p);
    }
    None
}

fn flag_takes_value(flag: &str, value_flags: &[&str]) -> bool {
    value_flags.contains(&flag)
}
