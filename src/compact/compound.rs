use super::match_cmd::{invocation_argv, invokes_rtk, program_name, shell_split};

/// Parsed compound command split around `echo` dash/equals marker separators.
///
/// Each `commands` entry is one marker-delimited group. A group with a single
/// command keeps that command text; a group with consecutive commands is joined
/// so later matching treats the mixed output as unmatched rather than guessing
/// a second split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompoundPlan {
    pub commands: Vec<String>,
    pub markers: Vec<String>,
}

/// Output split into command chunks with the original separator lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompoundOutput {
    pub chunks: Vec<String>,
    pub separators: Vec<String>,
}

struct RawSegment {
    text: String,
    sep_after: Option<String>,
}

pub fn parse_compound_command(cmd: &str) -> Option<CompoundPlan> {
    let mut segments = split_top_level(cmd)?;
    if segments.len() < 2 {
        return None;
    }
    merge_cd_prefixes(&mut segments);
    if segments.len() < 2 {
        return None;
    }

    let mut commands = Vec::new();
    let mut markers = Vec::new();
    let mut group: Vec<String> = Vec::new();
    for (idx, seg) in segments.iter().enumerate() {
        if let Some(marker) = echo_marker(&seg.text) {
            // Markers cannot lead, trail, or sit next to another marker.
            if idx == 0 || group.is_empty() {
                return None;
            }
            commands.push(join_command_group(&group));
            group.clear();
            markers.push(marker);
        } else {
            group.push(seg.text.clone());
        }
    }
    if markers.is_empty() || group.is_empty() {
        return None;
    }
    commands.push(join_command_group(&group));
    if commands.len() != markers.len() + 1 {
        return None;
    }
    Some(CompoundPlan { commands, markers })
}

fn join_command_group(group: &[String]) -> String {
    if group.len() == 1 {
        group[0].clone()
    } else {
        group.join("; ")
    }
}

/// True when any top-level command segment invokes `rtk`.
pub fn command_uses_rtk(cmd: &str) -> bool {
    match split_top_level(cmd) {
        Some(segments) => segments.iter().any(|s| invokes_rtk(&s.text)),
        None => invokes_rtk(cmd),
    }
}

pub fn split_compound_output(raw: &str, markers: &[String]) -> Option<CompoundOutput> {
    if markers.is_empty() {
        return None;
    }
    let marker_count = raw
        .split_inclusive('\n')
        .filter(|line| {
            let core = line_core(line);
            markers.iter().any(|m| m == core)
        })
        .count();
    if marker_count != markers.len() {
        return None;
    }

    let mut chunks = vec![String::new()];
    let mut separators = Vec::new();
    let mut marker_idx = 0;
    for line in raw.split_inclusive('\n') {
        if marker_idx < markers.len() && line_core(line) == markers[marker_idx] {
            separators.push(line.to_string());
            chunks.push(String::new());
            marker_idx += 1;
        } else {
            chunks.last_mut().unwrap().push_str(line);
        }
    }
    if marker_idx != markers.len() || chunks.len() != markers.len() + 1 {
        return None;
    }
    Some(CompoundOutput { chunks, separators })
}

fn line_core(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

fn split_top_level(cmd: &str) -> Option<Vec<RawSegment>> {
    let chars: Vec<char> = cmd.chars().collect();
    let mut segments: Vec<RawSegment> = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut i = 0;

    while i < chars.len() {
        let r = chars[i];
        if escaped {
            if r == '\n' {
                return None;
            }
            cur.push(r);
            escaped = false;
            i += 1;
            continue;
        }
        if r == '\\' && !in_single {
            escaped = true;
            cur.push(r);
            i += 1;
            continue;
        }
        if r == '\'' && !in_double {
            in_single = !in_single;
            cur.push(r);
            i += 1;
            continue;
        }
        if r == '"' && !in_single {
            in_double = !in_double;
            cur.push(r);
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            if r == '`' || r == '(' || r == ')' || r == '{' || r == '}' {
                return None;
            }
            if r == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
                return None;
            }
            if r == '<' && i + 1 < chars.len() && chars[i + 1] == '<' {
                return None;
            }
            if r == '&' {
                if i + 1 < chars.len() && chars[i + 1] == '&' {
                    finish_segment(&mut segments, &mut cur, Some("&&"))?;
                    i += 2;
                    continue;
                }
                let prev = if i > 0 { Some(chars[i - 1]) } else { None };
                let next = chars.get(i + 1).copied();
                if prev == Some('>') || prev == Some('<') || next == Some('>') {
                    cur.push(r);
                    i += 1;
                    continue;
                }
                return None;
            }
            if r == '|' {
                if i + 1 < chars.len() && chars[i + 1] == '|' {
                    finish_segment(&mut segments, &mut cur, Some("||"))?;
                    i += 2;
                    continue;
                }
                cur.push(r);
                i += 1;
                continue;
            }
            if r == ';' || r == '\n' {
                let sep = if r == ';' { ";" } else { "\n" };
                finish_segment(&mut segments, &mut cur, Some(sep))?;
                i += 1;
                continue;
            }
        }
        cur.push(r);
        i += 1;
    }

    if in_single || in_double || escaped {
        return None;
    }
    if cur.trim().is_empty() {
        if segments.is_empty() {
            return None;
        }
        if let Some(last) = segments.last_mut() {
            last.sep_after = None;
        }
    } else {
        finish_segment(&mut segments, &mut cur, None)?;
    }
    Some(segments)
}

fn finish_segment(
    segments: &mut Vec<RawSegment>,
    cur: &mut String,
    sep_after: Option<&str>,
) -> Option<()> {
    let text = cur.trim().to_string();
    if text.is_empty() {
        return None;
    }
    cur.clear();
    segments.push(RawSegment {
        text,
        sep_after: sep_after.map(str::to_string),
    });
    Some(())
}

fn merge_cd_prefixes(segments: &mut Vec<RawSegment>) {
    let mut i = 0;
    while i < segments.len() {
        if is_cd_only(&segments[i].text) && segments[i].sep_after.as_deref() == Some("&&") {
            let mut end = i + 1;
            while end < segments.len()
                && is_cd_only(&segments[end].text)
                && segments[end].sep_after.as_deref() == Some("&&")
            {
                end += 1;
            }
            if end < segments.len() {
                let mut combined = segments[i].text.clone();
                for seg in &segments[i + 1..=end] {
                    combined.push_str(" && ");
                    combined.push_str(&seg.text);
                }
                let sep = segments[end].sep_after.clone();
                let merged = RawSegment {
                    text: combined,
                    sep_after: sep,
                };
                segments.splice(i..=end, [merged]);
            }
        }
        i += 1;
    }
}

fn is_cd_only(cmd: &str) -> bool {
    let parts = shell_split(cmd);
    if parts.len() < 2 || program_name(&parts[0]) != "cd" {
        return false;
    }
    !parts
        .iter()
        .any(|p| p == "&&" || p == "||" || p == ";" || p.contains('\n'))
}

fn echo_marker(segment: &str) -> Option<String> {
    let argv = invocation_argv(segment)?;
    let marker = if argv.len() == 2 && program_name(&argv[0]) == "echo" {
        argv[1].as_str()
    } else if argv.len() == 3
        && program_name(&argv[0]) == "printf"
        && (argv[1] == "%s\\n" || argv[1] == "%s\n" || argv[1] == "%s")
    {
        argv[2].as_str()
    } else {
        return None;
    };
    if is_safe_echo_marker(marker) {
        Some(marker.to_string())
    } else {
        None
    }
}

/// Accept a single `echo`/`printf` literal that starts with a dash, equals, or
/// hash run and otherwise contains only a conservative label charset.
fn is_safe_echo_marker(marker: &str) -> bool {
    if marker.len() < 3 {
        return false;
    }
    let prefixed = marker.starts_with("---")
        || marker.starts_with("===")
        || marker.starts_with("###")
        || (marker.starts_with("--") && marker.ends_with("--") && marker.len() >= 5);
    if !prefixed {
        return false;
    }
    marker.chars().all(|c| {
        c == '-'
            || c == '='
            || c == '_'
            || c == '.'
            || c == ' '
            || c == ':'
            || c == '#'
            || c.is_alphanumeric()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_echo_separated_compound() {
        let plan = parse_compound_command("git status; echo ---; ls -la").unwrap();
        assert_eq!(plan.commands, vec!["git status", "ls -la"]);
        assert_eq!(plan.markers, vec!["---"]);

        let plan = parse_compound_command("git status && echo === && ls -la").unwrap();
        assert_eq!(plan.commands, vec!["git status", "ls -la"]);
        assert_eq!(plan.markers, vec!["==="]);

        let plan =
            parse_compound_command("git status\necho ---\nls -la\necho ===\nmvn test").unwrap();
        assert_eq!(plan.commands.len(), 3);
        assert_eq!(plan.markers, vec!["---", "==="]);
    }

    #[test]
    fn parses_trailing_consecutive_commands() {
        let plan = parse_compound_command("git status; echo ---; ls -la; pwd").unwrap();
        assert_eq!(plan.markers, vec!["---"]);
        assert_eq!(plan.commands, vec!["git status", "ls -la; pwd"]);
    }

    #[test]
    fn parses_leading_consecutive_commands() {
        let plan = parse_compound_command("git status; ls -la; echo ---; pwd").unwrap();
        assert_eq!(plan.markers, vec!["---"]);
        assert_eq!(plan.commands, vec!["git status; ls -la", "pwd"]);
    }

    #[test]
    fn keeps_cd_prefix_with_next_command() {
        let plan = parse_compound_command("cd /repo && git status; echo ---; ls -la").unwrap();
        assert_eq!(plan.commands, vec!["cd /repo && git status", "ls -la"]);
        assert_eq!(plan.markers, vec!["---"]);
    }

    #[test]
    fn rejects_unsafe_or_unaligned_compounds() {
        assert!(parse_compound_command("git status; ls -la").is_none());
        assert!(parse_compound_command("echo ---; git status").is_none());
        assert!(parse_compound_command("git status; echo ---").is_none());
        assert!(parse_compound_command("git status; echo ---; ls -la;").is_some());
        assert!(parse_compound_command("git status; echo ---; $(ls)").is_none());
        assert!(parse_compound_command("git status; echo ---; `ls`").is_none());
        assert!(parse_compound_command("git status; echo ---; cat <<EOF").is_none());
        assert!(parse_compound_command("git status 'unterminated; echo ---; ls").is_none());
        assert!(parse_compound_command("git status && echo --- && ls").is_some());
        assert!(parse_compound_command("git status && echo other && ls").is_none());
    }

    #[test]
    fn accepts_quoted_markers_and_chained_cd_prefixes() {
        let plan =
            parse_compound_command("cd /a && cd /b && git status; echo '---'; ls -la").unwrap();
        assert_eq!(
            plan.commands,
            vec!["cd /a && cd /b && git status", "ls -la"]
        );
        assert_eq!(plan.markers, vec!["---"]);

        let plan = parse_compound_command("git status; echo \"===\"; ls").unwrap();
        assert_eq!(plan.markers, vec!["==="]);
    }

    #[test]
    fn rejects_more_unsafe_shell_forms() {
        for cmd in [
            "git status; echo ---; ls &",
            "git status; echo ---; (ls)",
            "git status; echo ---; { ls; }",
            "git status; echo ---; ls\\\n-la",
            "git status;; echo ---; ls",
            "git status; echo ---; \"unterminated",
        ] {
            assert!(parse_compound_command(cmd).is_none(), "{}", cmd);
        }
        assert!(parse_compound_command("git status 2>&1; echo ---; ls -la").is_some());
        assert!(parse_compound_command("git status | head -n 5; echo ---; ls -la").is_some());
    }

    #[test]
    fn splits_output_only_on_matching_marker_lines() {
        let markers = vec!["---".to_string()];
        let out = split_compound_output("one\n---\ntwo\n", &markers).unwrap();
        assert_eq!(out.chunks, vec!["one\n", "two\n"]);
        assert_eq!(out.separators, vec!["---\n"]);

        let out = split_compound_output("one\r\n---\r\ntwo\r\n", &markers).unwrap();
        assert_eq!(out.chunks, vec!["one\r\n", "two\r\n"]);
        assert_eq!(out.separators, vec!["---\r\n"]);

        let out = split_compound_output("one\n---\ntwo", &markers).unwrap();
        assert_eq!(out.chunks, vec!["one\n", "two"]);
        assert_eq!(out.separators, vec!["---\n"]);

        assert!(split_compound_output("one\ntwo\n", &markers).is_none());
        assert!(split_compound_output("one\n---\ntwo\n---\n", &markers).is_none());

        let both = vec!["---".to_string(), "===".to_string()];
        assert!(split_compound_output("a\n===\nb\n---\nc\n", &both).is_none());
    }

    #[test]
    fn parses_labeled_and_expanded_markers() {
        let plan = parse_compound_command("git status; echo ===GBK2; ls -la").unwrap();
        assert_eq!(plan.commands, vec!["git status", "ls -la"]);
        assert_eq!(plan.markers, vec!["===GBK2"]);

        for (cmd, marker) in [
            (
                "git status; echo '--- repo status'; ls -la",
                "--- repo status",
            ),
            ("git status; echo ====; ls -la", "===="),
            ("git status; echo '=== OPS ==='; ls -la", "=== OPS ==="),
            ("git status; echo \"---FILES---\"; ls -la", "---FILES---"),
            ("git status; echo \"### 确认要点\"; ls", "### 确认要点"),
            (
                "git status; echo \"=== 确认要点 ===\"; ls",
                "=== 确认要点 ===",
            ),
            ("git status; printf '%s\\n' '-- xxx --'; ls", "-- xxx --"),
        ] {
            let plan = parse_compound_command(cmd).unwrap_or_else(|| panic!("{}", cmd));
            assert_eq!(plan.markers, vec![marker], "cmd {}", cmd);
        }
    }

    #[test]
    fn rejects_unsafe_echo_markers() {
        for cmd in [
            "git status; echo playwright; ls -la",
            "git status; echo hi; ls -la",
            "git status; echo ===$HOME; ls -la",
            "git status; echo '=== $(ls)'; ls -la",
        ] {
            assert!(parse_compound_command(cmd).is_none(), "{}", cmd);
        }
    }
}
