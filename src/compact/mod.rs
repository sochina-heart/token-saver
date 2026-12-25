mod compact_find;
mod compact_git_branch;
mod compact_git_diff;
mod compact_git_log;
mod compact_git_reflog;
mod compact_git_show;
mod compact_git_stash;
mod compact_git_status;
mod compact_grep;
mod compact_ls;
mod compact_tree;
pub mod match_cmd;
mod registry;
pub mod util;

pub use compact_find::FindCompactor;
pub use compact_git_branch::GitBranchCompactor;
pub use compact_git_diff::GitDiffCompactor;
pub use compact_git_log::GitLogCompactor;
pub use compact_git_reflog::GitReflogCompactor;
pub use compact_git_show::GitShowCompactor;
pub use compact_git_stash::GitStashCompactor;
pub use compact_git_status::GitStatusCompactor;
pub use compact_grep::GrepCompactor;
pub use compact_ls::LsCompactor;
pub use compact_tree::TreeCompactor;
pub use registry::Registry;

use serde_json::{Map, Value};

/// Tool input map, matching the Go `map[string]any` shape.
pub type ToolInput = Map<String, Value>;

/// Compactor is the single interface all compactors implement.
pub trait Compactor: Send + Sync {
    fn name(&self) -> &'static str;
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool;
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String>;
}

#[derive(Debug, Clone, Default)]
pub struct Context {
    #[allow(dead_code)]
    pub tool_name: String,
    pub tool_input: ToolInput,
}

impl Context {
    #[allow(dead_code)]
    pub fn with_command(command: &str) -> Self {
        let mut input = ToolInput::new();
        input.insert("command".to_string(), Value::String(command.to_string()));
        Self {
            tool_name: "Bash".to_string(),
            tool_input: input,
        }
    }
}

#[allow(dead_code)]
pub fn extract_command(tool_input: &ToolInput) -> String {
    tool_input
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests;
