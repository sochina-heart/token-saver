use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

fn ansi_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\x1b\[[0-9;]*[a-zA-Z]").unwrap())
}

/// StripANSI removes ANSI escape sequences from a string.
pub fn strip_ansi(s: &str) -> String {
    ansi_re().replace_all(s, "").into_owned()
}

/// HumanSize formats byte count as human-readable: 1234567 → "1.2M".
#[allow(dead_code)]
pub fn human_size(bytes: i64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1}G", bytes as f64 / (1u64 << 30) as f64)
    } else if bytes >= 1 << 20 {
        format!("{:.1}M", bytes as f64 / (1u64 << 20) as f64)
    } else if bytes >= 1 << 10 {
        format!("{:.1}K", bytes as f64 / (1u64 << 10) as f64)
    } else {
        format!("{}", bytes)
    }
}

/// TruncateLine truncates a line to maxLen chars, preserving context around pattern.
pub fn truncate_line(line: &str, max_len: usize, pattern: &str) -> String {
    let runes: Vec<char> = line.chars().collect();
    if runes.len() <= max_len {
        return line.to_string();
    }

    if !pattern.is_empty() {
        let lower = line.to_lowercase();
        let pat_lower = pattern.to_lowercase();
        if let Some(idx) = lower.find(&pat_lower) {
            let char_pos = lower[..idx].chars().count();
            let mut start = char_pos as isize - (max_len / 3) as isize;
            if start < 0 {
                start = 0;
            }
            let mut end = start as usize + max_len;
            if end > runes.len() {
                end = runes.len();
                start = end as isize - max_len as isize;
                if start < 0 {
                    start = 0;
                }
            }
            let start = start as usize;
            let slice: String = runes[start..end].iter().collect();
            if start > 0 && end < runes.len() {
                return format!("...{}...", slice);
            } else if start > 0 {
                return format!("...{}", slice);
            } else {
                return format!("{}...", slice);
            }
        }
    }

    let keep = max_len.saturating_sub(3);
    let s: String = runes[..keep].iter().collect();
    format!("{}...", s)
}

/// CompactPath shortens a long path: /very/long/deeply/nested/file.go → /very/.../nested/file.go
pub fn compact_path(path: &str, max_len: usize) -> String {
    if path.len() <= max_len {
        return path.to_string();
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() <= 3 {
        return path.to_string();
    }
    format!(
        "{}/.../{}/{}",
        parts[0],
        parts[parts.len() - 2],
        parts[parts.len() - 1]
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirGroup {
    pub dir: String,
    pub files: Vec<String>,
}

/// GroupByDir groups a list of paths by their parent directory.
pub fn group_by_dir(paths: &[String]) -> Vec<DirGroup> {
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for p in paths {
        let (dir, file) = split_path(p);
        if !groups.contains_key(&dir) {
            order.push(dir.clone());
        }
        groups.entry(dir).or_default().push(file.to_string());
    }
    order
        .into_iter()
        .map(|dir| {
            let files = groups.remove(&dir).unwrap_or_default();
            DirGroup { dir, files }
        })
        .collect()
}

fn split_path(path: &str) -> (String, String) {
    match path.rfind('/') {
        None => (".".to_string(), path.to_string()),
        Some(idx) => (path[..idx].to_string(), path[idx + 1..].to_string()),
    }
}

/// DirNode is a directory in a path tree.
#[derive(Debug, Default)]
pub struct DirNode {
    pub files: Vec<String>,
    pub sub_order: Vec<String>,
    pub sub_dirs: HashMap<String, DirNode>,
}

pub fn new_dir_node() -> DirNode {
    DirNode {
        files: Vec::new(),
        sub_order: Vec::new(),
        sub_dirs: HashMap::new(),
    }
}

/// BuildDirTree folds a flat list of paths into a DirNode tree.
pub fn build_dir_tree(paths: &[String]) -> DirNode {
    let mut root = new_dir_node();
    for p in paths {
        if p.is_empty() {
            continue;
        }
        let parts: Vec<&str> = p.split('/').collect();
        let mut cur: &mut DirNode = &mut root;
        for (i, part) in parts.iter().enumerate() {
            if i == parts.len() - 1 {
                cur.files.push((*part).to_string());
                break;
            }
            if part.is_empty() {
                continue;
            }
            if !cur.sub_dirs.contains_key(*part) {
                cur.sub_dirs.insert((*part).to_string(), new_dir_node());
                cur.sub_order.push((*part).to_string());
            }
            cur = cur.sub_dirs.get_mut(*part).unwrap();
        }
    }
    root
}

/// CountFiles returns the total number of file leaves under node, recursively.
pub fn count_files(node: &DirNode) -> usize {
    let mut n = node.files.len();
    for sub in &node.sub_order {
        if let Some(child) = node.sub_dirs.get(sub) {
            n += count_files(child);
        }
    }
    n
}

/// isDigits reports whether s is a non-empty string of ASCII digits.
pub fn is_digits(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    s.bytes().all(|b| b.is_ascii_digit())
}

/// Keep the first `max` lines and append a visible omission count.
/// When `lines` already fits, return `raw` unchanged so callers keep original formatting.
pub fn cap_head_lines(raw: &str, lines: &[&str], max: usize, more_label: &str) -> String {
    if lines.len() <= max {
        return raw.to_string();
    }
    let mut b = String::new();
    for l in &lines[..max] {
        b.push_str(l);
        b.push('\n');
    }
    b.push_str(&format!("... +{} more {}\n", lines.len() - max, more_label));
    if b.len() > raw.len() {
        raw.to_string()
    } else {
        b
    }
}
