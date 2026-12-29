use super::match_cmd::{extract_command_str, match_command};
use super::util::{build_dir_tree, count_files, DirNode};
use super::{Compactor, Context, ToolInput};
use std::collections::HashMap;

const FIND_MAX_DIRS: usize = 20;
const FIND_MAX_FILES_PER_DIR: usize = 20;
const FIND_MAX_EXTENSIONS: usize = 5;
const FIND_HIDDEN_FOOTER_CAP: usize = 50;

pub struct FindCompactor;

impl Compactor for FindCompactor {
    fn name(&self) -> &'static str {
        "find"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        match_command(extract_command_str(tool_input), "find", "")
    }

    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String> {
        let mut paths: Vec<String> = Vec::new();
        for line in raw.trim().split('\n') {
            let line = line.trim();
            let line = line.strip_prefix("./").unwrap_or(line);
            if line.is_empty() || line == "." {
                continue;
            }
            paths.push(line.to_string());
        }
        if paths.is_empty() {
            return Ok(raw.to_string());
        }

        let prefix = common_prefix(&paths);
        if !prefix.is_empty() {
            for p in paths.iter_mut() {
                if let Some(stripped) = p.strip_prefix(&prefix) {
                    *p = stripped.to_string();
                }
            }
        }

        let mut ext_count: HashMap<String, usize> = HashMap::new();
        for p in &paths {
            if let Some(dot) = p.rfind('.') {
                let last_slash = p.rfind('/').map(|i| i as isize).unwrap_or(-1);
                if dot as isize > last_slash {
                    *ext_count.entry(p[dot..].to_string()).or_insert(0) += 1;
                }
            }
        }

        let tree = build_dir_tree(&paths);
        let total_dirs = count_dirs(&tree);

        let mut b = String::new();
        if !prefix.is_empty() {
            b.push_str(&format!("root: {}\n", prefix.trim_end_matches('/')));
        }
        b.push_str(&format!("{} files, {} dirs:\n\n", paths.len(), total_dirs));

        let max_dirs = ctx.limit(FIND_MAX_DIRS);
        let max_files_per_dir = ctx.limit(FIND_MAX_FILES_PER_DIR);
        let max_extensions = ctx.limit(FIND_MAX_EXTENSIONS);
        let hidden_footer_cap = ctx.limit(FIND_HIDDEN_FOOTER_CAP);

        let mut st = TreeEmitState {
            b,
            dir_budget: max_dirs,
            dirs_dropped: 0,
            hidden: Vec::new(),
            max_files_per_dir,
        };
        emit_find_tree(&mut st, &tree, 0, "");

        if st.dirs_dropped > 0 {
            st.b.push_str(&format!("... +{} more dirs\n", st.dirs_dropped));
        }

        if !st.hidden.is_empty() && st.hidden.len() <= hidden_footer_cap {
            st.b.push_str(&format!("\nhidden ({}):\n", st.hidden.len()));
            for h in &st.hidden {
                st.b.push_str(h);
                st.b.push('\n');
            }
        }

        if ext_count.len() > 1 {
            let mut exts: Vec<(String, usize)> = ext_count.into_iter().collect();
            // Count first, then name, so tied extensions keep a stable order and
            // the same truncated set across process restarts.
            exts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            if exts.len() > max_extensions {
                exts.truncate(max_extensions);
            }
            st.b.push_str("\next:");
            for (ext, n) in &exts {
                st.b.push_str(&format!(" {}({})", ext, n));
            }
            st.b.push('\n');
        }

        let out = st.b;
        if out.len() >= raw.len() {
            return Ok(raw.to_string());
        }
        Ok(out)
    }
}

struct TreeEmitState {
    b: String,
    dir_budget: usize,
    dirs_dropped: usize,
    hidden: Vec<String>,
    max_files_per_dir: usize,
}

fn emit_find_tree(st: &mut TreeEmitState, node: &DirNode, indent: usize, path_prefix: &str) {
    let pad = "  ".repeat(indent);

    let mut overflow = 0;
    let files_len = node.files.len();
    let mut shown = files_len;
    if files_len > st.max_files_per_dir {
        overflow = files_len - st.max_files_per_dir;
        for f in &node.files[st.max_files_per_dir..] {
            st.hidden.push(join_path(path_prefix, f));
        }
        shown = st.max_files_per_dir;
    }
    for f in &node.files[..shown] {
        st.b.push_str(&format!("{}- {}\n", pad, f));
    }
    if overflow > 0 {
        st.b.push_str(&format!("{}- ... +{} more\n", pad, overflow));
    }

    for sub in &node.sub_order {
        if st.dir_budget == 0 {
            st.dirs_dropped += 1;
            continue;
        }
        st.dir_budget -= 1;
        let child = &node.sub_dirs[sub];
        let total = count_files(child);
        if total > 0 {
            st.b.push_str(&format!("{}{}/ ({} files)\n", pad, sub, total));
        } else {
            st.b.push_str(&format!("{}{}/\n", pad, sub));
        }
        emit_find_tree(st, child, indent + 1, &join_path(path_prefix, sub));
    }
}

fn count_dirs(node: &DirNode) -> usize {
    let mut n = node.sub_order.len();
    for sub in &node.sub_order {
        n += count_dirs(&node.sub_dirs[sub]);
    }
    n
}

fn join_path(prefix: &str, leaf: &str) -> String {
    if prefix.is_empty() {
        leaf.to_string()
    } else {
        format!("{}/{}", prefix, leaf)
    }
}

fn common_prefix(paths: &[String]) -> String {
    if paths.is_empty() {
        return String::new();
    }
    let first = &paths[0];
    let bytes = first.as_bytes();
    let mut prefix = String::new();
    for i in 0..bytes.len() {
        if bytes[i] != b'/' {
            continue;
        }
        let candidate = &first[..=i];
        let mut all_match = true;
        for p in &paths[1..] {
            if !p.starts_with(candidate) {
                all_match = false;
                break;
            }
        }
        if all_match {
            prefix = candidate.to_string();
        } else {
            break;
        }
    }
    prefix
}
