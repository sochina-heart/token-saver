use super::match_cmd::{extract_command_str, match_command};
use super::util::{build_dir_tree, count_files, DirNode};
use super::{Compactor, Context, ToolInput};
use std::collections::{HashMap, HashSet};

const LS_LONG_SKIP_BELOW: usize = 20;
const LS_SHORT_MAX_LINES: usize = 80;

fn is_noise_dir(name: &str) -> bool {
    matches!(
        name,
        "node_modules"
            | ".git"
            | "target"
            | "__pycache__"
            | ".next"
            | "dist"
            | "build"
            | ".cache"
            | ".turbo"
            | ".vercel"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".tox"
            | ".venv"
            | "venv"
            | "coverage"
            | ".nyc_output"
            | ".DS_Store"
            | "Thumbs.db"
            | ".idea"
            | ".vscode"
    )
}

pub struct LsCompactor;

impl Compactor for LsCompactor {
    fn name(&self) -> &'static str {
        "ls"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(&cmd, "ls", "") {
            return false;
        }
        if ls_cmd_has_flag(&cmd, 'd') || ls_has_long_flag(&cmd, "--directory") {
            return false;
        }
        true
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let cmd = extract_command_str(&ctx.tool_input);
        if ls_cmd_has_flag(&cmd, 'R') {
            Ok(compact_ls_recursive(raw))
        } else if ls_cmd_has_flag(&cmd, 'l') {
            Ok(compact_ls_long(raw))
        } else {
            Ok(compact_ls_short(raw))
        }
    }
}

fn ls_has_long_flag(cmd: &str, name: &str) -> bool {
    cmd.split_whitespace().any(|field| field == name)
}

fn ls_cmd_has_flag(cmd: &str, flag: char) -> bool {
    for field in cmd.split_whitespace() {
        if field.starts_with('-') && !field.starts_with("--") && field.contains(flag) {
            return true;
        }
    }
    false
}

fn compact_ls_long(raw: &str) -> String {
    struct ParsedLine<'a> {
        entry: Option<LsEntry>,
        raw: &'a str,
        is_noop: bool,
    }

    let mut parsed: Vec<ParsedLine> = Vec::new();
    let mut non_noise = 0usize;
    for line in raw.split('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("total ") {
            parsed.push(ParsedLine {
                entry: None,
                raw: line,
                is_noop: true,
            });
            continue;
        }
        let entry = parse_ls_line(trimmed);
        if let Some(e) = &entry {
            if e.name != "." && e.name != ".." && !is_noise_dir(&e.name) {
                non_noise += 1;
            }
        }
        parsed.push(ParsedLine {
            entry,
            raw: line,
            is_noop: false,
        });
    }

    if non_noise < LS_LONG_SKIP_BELOW {
        let mut b = String::new();
        for p in &parsed {
            if p.is_noop {
                continue;
            }
            match &p.entry {
                None => {
                    b.push_str(p.raw);
                    b.push('\n');
                }
                Some(e) => {
                    if e.name == "." || e.name == ".." || is_noise_dir(&e.name) {
                        continue;
                    }
                    b.push_str(p.raw);
                    b.push('\n');
                }
            }
        }
        return b;
    }

    let mut out: Vec<String> = Vec::new();
    let mut dir_count = 0usize;
    let mut file_count = 0usize;
    for p in &parsed {
        if p.is_noop {
            continue;
        }
        let entry = match &p.entry {
            Some(e) => e,
            None => continue,
        };
        if entry.name == "." || entry.name == ".." || is_noise_dir(&entry.name) {
            continue;
        }
        if entry.is_dir {
            out.push(format!("{}/", entry.name));
            dir_count += 1;
        } else if entry.is_link {
            out.push(format!("{} → {}", entry.name, entry.link_target));
            file_count += 1;
        } else {
            out.push(format!("{}  {}", entry.name, entry.size));
            file_count += 1;
        }
    }

    let mut result = out.join("\n");
    if dir_count > 0 || file_count > 0 {
        result.push_str(&format!("\n\n{} files, {} dirs", file_count, dir_count));
    }
    result.push('\n');
    result
}

fn compact_ls_short(raw: &str) -> String {
    let trimmed_raw = raw.trim_end_matches('\n');
    let lines: Vec<&str> = trimmed_raw.split('\n').collect();

    let mut kept: Vec<String> = Vec::new();
    let mut hidden: Vec<String> = Vec::new();
    let mut saw_suffix_strip = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if looks_like_column_ls_line(trimmed) {
            return raw.to_string();
        }
        let (name, stripped) = strip_ls_type_marker(trimmed);
        if stripped {
            saw_suffix_strip = true;
        }
        let bare = name.strip_suffix('/').unwrap_or(&name).to_string();
        if is_noise_dir(&bare) {
            hidden.push(bare);
            continue;
        }
        kept.push(name.to_string());
    }

    if !saw_suffix_strip && hidden.is_empty() && kept.len() <= LS_SHORT_MAX_LINES {
        return raw.to_string();
    }

    let mut b = String::new();
    if kept.len() <= LS_SHORT_MAX_LINES {
        b.push_str(&kept.join("\n"));
    } else {
        b.push_str(&kept[..LS_SHORT_MAX_LINES].join("\n"));
        b.push('\n');
        b.push_str(&format!(
            "...+{} more entries",
            kept.len() - LS_SHORT_MAX_LINES
        ));
    }
    if !hidden.is_empty() {
        b.push_str(&format!(
            "\n\nhidden ({}): {}",
            hidden.len(),
            hidden.join(", ")
        ));
    }
    b.push('\n');
    b
}

fn strip_ls_type_marker(name: &str) -> (String, bool) {
    if name.is_empty() {
        return (name.to_string(), false);
    }
    let last = name.chars().last().unwrap();
    match last {
        '*' | '=' | '@' | '|' => (name[..name.len() - last.len_utf8()].to_string(), true),
        _ => (name.to_string(), false),
    }
}

fn looks_like_column_ls_line(line: &str) -> bool {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 3 {
        return false;
    }
    for f in fields {
        if f.starts_with('-') || f.contains('/') {
            return false;
        }
    }
    true
}

struct LsSection {
    dir: String,
    entries: Vec<LsEntry>,
    plain: Vec<String>,
    skip: bool,
}

fn compact_ls_recursive(raw: &str) -> String {
    let mut sections = parse_ls_recursive(raw);
    infer_root_section(&mut sections);

    let mut known_dirs: HashSet<String> = HashSet::new();
    for s in &sections {
        if !s.skip {
            known_dirs.insert(s.dir.clone());
        }
    }

    let mut paths: Vec<String> = Vec::new();
    let mut size_for: HashMap<String, String> = HashMap::new();
    for s in &sections {
        if s.skip {
            continue;
        }
        for entry in &s.entries {
            if entry.name == "." || entry.name == ".." || entry.is_dir || is_noise_dir(&entry.name)
            {
                continue;
            }
            let path = join_ls_path(&s.dir, &entry.name);
            if entry.is_link {
                size_for.insert(path.clone(), format!("→ {}", entry.link_target));
            } else {
                size_for.insert(path.clone(), entry.size.to_string());
            }
            paths.push(path);
        }
        for name in &s.plain {
            if name == "." || name == ".." || is_noise_dir(name) {
                continue;
            }
            let full = join_ls_path(&s.dir, name);
            if known_dirs.contains(&full) {
                continue;
            }
            paths.push(full);
        }
    }

    if paths.is_empty() {
        return raw.to_string();
    }

    let tree = build_dir_tree(&paths);
    let mut b = String::new();
    emit_ls_tree(&mut b, &tree, 0, "", &size_for);
    b
}

fn infer_root_section(sections: &mut Vec<LsSection>) {
    if sections.len() < 2 {
        return;
    }
    if sections[0].dir != "." {
        return;
    }
    let mut prefix = sections[1].dir.clone();
    for s in &sections[2..] {
        prefix = longest_dir_prefix(&prefix, &s.dir);
        if prefix.is_empty() {
            return;
        }
    }
    if prefix.is_empty() || prefix == "." {
        return;
    }
    sections[0].dir = prefix;
}

fn longest_dir_prefix(a: &str, b: &str) -> String {
    let ap: Vec<&str> = a.split('/').collect();
    let bp: Vec<&str> = b.split('/').collect();
    let n = ap.len().min(bp.len());
    let mut shared: Vec<&str> = Vec::new();
    for i in 0..n {
        if ap[i] != bp[i] {
            break;
        }
        shared.push(ap[i]);
    }
    shared.join("/")
}

fn parse_ls_recursive(raw: &str) -> Vec<LsSection> {
    let mut out: Vec<LsSection> = Vec::new();
    let mut cur = LsSection {
        dir: ".".to_string(),
        entries: Vec::new(),
        plain: Vec::new(),
        skip: false,
    };
    let mut dirty = false;

    for line in raw.split('\n') {
        let trimmed = line.trim();

        if is_ls_section_header(trimmed) {
            if dirty {
                out.push(std::mem::replace(
                    &mut cur,
                    LsSection {
                        dir: ".".to_string(),
                        entries: Vec::new(),
                        plain: Vec::new(),
                        skip: false,
                    },
                ));
            }
            let mut dir = trimmed.strip_suffix(':').unwrap_or(trimmed).to_string();
            if let Some(stripped) = dir.strip_prefix("./") {
                dir = stripped.to_string();
            }
            if dir.is_empty() {
                dir = ".".to_string();
            }
            let parts: Vec<&str> = dir.split('/').collect();
            let skip = is_noise_dir(parts[parts.len() - 1]);
            cur = LsSection {
                dir,
                entries: Vec::new(),
                plain: Vec::new(),
                skip,
            };
            dirty = true;
            continue;
        }

        if cur.skip || trimmed.is_empty() || trimmed.starts_with("total ") {
            continue;
        }

        if let Some(entry) = parse_ls_line(trimmed) {
            cur.entries.push(entry);
        } else {
            cur.plain.push(trimmed.to_string());
        }
        dirty = true;
    }
    if dirty {
        out.push(cur);
    }
    out
}

fn is_ls_section_header(line: &str) -> bool {
    if !line.ends_with(':') || line.len() < 2 {
        return false;
    }
    let path_part = &line[..line.len() - 1];
    if path_part.is_empty() {
        return false;
    }
    for r in path_part.chars() {
        if r == ' ' || r == '\t' || r == ':' {
            return false;
        }
    }
    true
}

fn join_ls_path(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir == "." {
        name.to_string()
    } else {
        format!("{}/{}", dir, name)
    }
}

fn join_path(prefix: &str, leaf: &str) -> String {
    if prefix.is_empty() {
        leaf.to_string()
    } else {
        format!("{}/{}", prefix, leaf)
    }
}

fn emit_ls_tree(
    b: &mut String,
    node: &DirNode,
    indent: usize,
    path_prefix: &str,
    size_for: &HashMap<String, String>,
) {
    let pad = "  ".repeat(indent);
    for f in &node.files {
        let full = join_path(path_prefix, f);
        if let Some(sz) = size_for.get(&full) {
            if !sz.is_empty() {
                b.push_str(&format!("{}- {}  {}\n", pad, f, sz));
                continue;
            }
        }
        b.push_str(&format!("{}- {}\n", pad, f));
    }
    for sub in &node.sub_order {
        let child = &node.sub_dirs[sub];
        let total = count_files(child);
        if total > 0 {
            b.push_str(&format!("{}{}/ ({} files)\n", pad, sub, total));
        } else {
            b.push_str(&format!("{}{}/\n", pad, sub));
        }
        emit_ls_tree(b, child, indent + 1, &join_path(path_prefix, sub), size_for);
    }
}

#[derive(Debug)]
struct LsEntry {
    is_dir: bool,
    is_link: bool,
    name: String,
    link_target: String,
    size: i64,
}

fn parse_ls_line(line: &str) -> Option<LsEntry> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 9 {
        return None;
    }
    let perms = fields[0];
    if perms.len() < 2 {
        return None;
    }
    let is_dir = perms.as_bytes()[0] == b'd';
    let is_link = perms.as_bytes()[0] == b'l';
    let size = fields[4].parse::<i64>().unwrap_or(0);
    let name_fields = &fields[8..];
    let mut name = name_fields[0].to_string();
    let mut link_target = String::new();
    if is_link {
        for (i, f) in name_fields.iter().enumerate() {
            if *f == "->" && i + 1 < name_fields.len() {
                name = name_fields[..i].join(" ");
                link_target = name_fields[i + 1..].join(" ");
                break;
            }
        }
    } else if name_fields.len() > 1 {
        name = name_fields.join(" ");
    }
    Some(LsEntry {
        is_dir,
        is_link,
        name,
        link_target,
        size,
    })
}
