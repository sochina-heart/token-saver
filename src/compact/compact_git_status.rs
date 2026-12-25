use super::match_cmd::{extract_command_str, match_command};
use super::util::strip_ansi;
use super::{Compactor, Context, ToolInput};

const MAX_FILES_PER_CATEGORY: usize = 15;

pub struct GitStatusCompactor;

impl Compactor for GitStatusCompactor {
    fn name(&self) -> &'static str {
        "git_status"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        if tool_name != "Bash" {
            return false;
        }
        let cmd = extract_command_str(tool_input);
        if !match_command(cmd, "git", "status") {
            return false;
        }
        !git_status_is_porcelain_cmd(cmd)
    }

    fn compact(&self, raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        Ok(compact_human_status(&strip_ansi(raw)))
    }
}

fn git_status_is_porcelain_cmd(cmd: &str) -> bool {
    for field in cmd.split_whitespace() {
        if field == "--porcelain"
            || field == "--short"
            || field == "-s"
            || field.starts_with("--porcelain=")
        {
            return true;
        }
    }
    false
}

#[derive(Default)]
struct StatusCategory {
    header: &'static str,
    files: Vec<String>,
}

fn compact_human_status(raw: &str) -> String {
    let mut branch_line = String::new();
    let mut clean_msg = String::new();
    let mut category = "";
    let mut staged = StatusCategory {
        header: "Changes to be committed:",
        ..Default::default()
    };
    let mut not_staged = StatusCategory {
        header: "Changes not staged for commit:",
        ..Default::default()
    };
    let mut untracked = StatusCategory {
        header: "Untracked files:",
        ..Default::default()
    };
    let mut unmerged = StatusCategory {
        header: "Unmerged paths:",
        ..Default::default()
    };

    for line in raw.split('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.starts_with("On branch ") || trimmed.starts_with("HEAD detached") {
            branch_line = trimmed.to_string();
            continue;
        }
        if trimmed.starts_with("Your branch is ahead")
            || trimmed.starts_with("Your branch is behind")
            || trimmed.starts_with("Your branch and ")
            || trimmed.starts_with("Your branch is up to date")
        {
            continue;
        }
        if trimmed.starts_with('(') {
            continue;
        }

        if trimmed.starts_with("Changes to be committed") {
            category = "staged";
            continue;
        }
        if trimmed.starts_with("Changes not staged") {
            category = "notStaged";
            continue;
        }
        if trimmed.starts_with("Untracked files") {
            category = "untracked";
            continue;
        }
        if trimmed.starts_with("Unmerged paths") {
            category = "unmerged";
            continue;
        }

        if trimmed.starts_with("nothing to commit")
            || trimmed.starts_with("nothing added")
            || trimmed.starts_with("no changes")
        {
            clean_msg = trimmed.to_string();
            continue;
        }

        let entry = trimmed;
        match category {
            "staged" => staged.files.push(entry.to_string()),
            "notStaged" => not_staged.files.push(entry.to_string()),
            "untracked" => untracked.files.push(format!("untracked:  {}", entry)),
            "unmerged" => unmerged.files.push(entry.to_string()),
            _ => {}
        }
    }

    let has_files = !staged.files.is_empty()
        || !not_staged.files.is_empty()
        || !untracked.files.is_empty()
        || !unmerged.files.is_empty();

    let mut b = String::new();
    if !branch_line.is_empty() {
        b.push_str(&branch_line);
        b.push('\n');
    }

    if !has_files {
        if clean_msg.is_empty() {
            clean_msg = "nothing to commit, working tree clean".to_string();
        }
        b.push('\n');
        b.push_str(&clean_msg);
        b.push('\n');
        return b;
    }

    write_category(&mut b, &staged);
    write_category(&mut b, &not_staged);
    write_category(&mut b, &unmerged);
    write_category(&mut b, &untracked);
    b
}

fn write_category(b: &mut String, cat: &StatusCategory) {
    if cat.files.is_empty() {
        return;
    }
    b.push('\n');
    b.push_str(cat.header);
    b.push('\n');
    let limit = MAX_FILES_PER_CATEGORY.min(cat.files.len());
    for f in &cat.files[..limit] {
        b.push_str(&format!("\t{}\n", f));
    }
    if cat.files.len() > MAX_FILES_PER_CATEGORY {
        b.push_str(&format!(
            "\t... +{} more\n",
            cat.files.len() - MAX_FILES_PER_CATEGORY
        ));
    }
}
