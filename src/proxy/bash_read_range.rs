use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BashReadRange {
    pub path: String,
    pub range_from: i64,
    pub range_to: i64,
}

struct Patterns {
    env_prefix: Regex,
    cd_wrap: Regex,
    nl_pipe_sed: Regex,
    sed_range: Regex,
    head_n: Regex,
    tail_n: Regex,
    whole_file: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| Patterns {
        env_prefix: Regex::new(r"^(?:[A-Z_][A-Z0-9_]*=\S+\s+)+").unwrap(),
        cd_wrap: Regex::new(r"^cd\s+\S+\s*&&\s*").unwrap(),
        nl_pipe_sed: Regex::new(r"^nl\s+-ba\s+(\S+)\s*\|\s*sed\s+-n\s+'(\d+),(\d+)p'\s*$").unwrap(),
        sed_range: Regex::new(r"^sed\s+-n\s+'(\d+),(\d+)p'\s+(\S+)\s*$").unwrap(),
        head_n: Regex::new(r"^head\s+-n\s+(\d+)\s+(\S+)\s*$").unwrap(),
        tail_n: Regex::new(r"^tail\s+-n\s+(\d+)\s+(\S+)\s*$").unwrap(),
        whole_file: Regex::new(r"^(?:cat|less|more|nl(?:\s+-\S+)*)\s+(\S+)\s*$").unwrap(),
    })
}

pub fn parse_bash_read_range(cmd: &str) -> Option<BashReadRange> {
    let p = patterns();
    let s = cmd.trim();
    let s = p.env_prefix.replace(s, "").into_owned();
    let s = p.cd_wrap.replace(&s, "").into_owned();
    let s = s.trim();

    if let Some(m) = p.nl_pipe_sed.captures(s) {
        let from: i64 = m[2].parse().unwrap_or(0);
        let to: i64 = m[3].parse().unwrap_or(0);
        return finish(&m[1], from, to);
    }
    if let Some(m) = p.sed_range.captures(s) {
        let from: i64 = m[1].parse().unwrap_or(0);
        let to: i64 = m[2].parse().unwrap_or(0);
        return finish(&m[3], from, to);
    }
    if let Some(m) = p.head_n.captures(s) {
        let n: i64 = m[1].parse().unwrap_or(0);
        return finish(&m[2], 1, n);
    }
    if let Some(m) = p.tail_n.captures(s) {
        let n: i64 = m[1].parse().unwrap_or(0);
        return finish(&m[2], -n, -1);
    }
    if let Some(m) = p.whole_file.captures(s) {
        return finish(&m[1], 0, 0);
    }
    None
}

fn finish(path: &str, from: i64, to: i64) -> Option<BashReadRange> {
    if path.is_empty() || path.starts_with('-') || path.starts_with("/dev") {
        return None;
    }
    Some(BashReadRange {
        path: path.to_string(),
        range_from: from,
        range_to: to,
    })
}
