mod compact_cargo;
mod compact_find;
mod compact_git_branch;
mod compact_git_diff;
mod compact_git_listing;
mod compact_git_log;
mod compact_git_reflog;
mod compact_git_show;
mod compact_git_stash;
mod compact_git_status;
mod compact_go;
mod compact_gradle;
mod compact_grep;
mod compact_install;
mod compact_js;
mod compact_lint;
mod compact_ls;
mod compact_make;
mod compact_maven;
mod compact_more;
mod compact_ops;
mod compact_pytest;
mod compact_tree;
mod compound;
mod filter;
mod json_out;
pub mod level;
pub mod match_cmd;
mod registry;
pub mod util;

pub use compact_cargo::CargoCompactor;
pub use compact_find::FindCompactor;
pub use compact_git_branch::GitBranchCompactor;
pub use compact_git_diff::{compact_unified_diff, GitDiffCompactor};
pub use compact_git_log::GitLogCompactor;
pub use compact_git_reflog::GitReflogCompactor;
pub use compact_git_show::GitShowCompactor;
pub use compact_git_stash::GitStashCompactor;
pub use compact_git_status::GitStatusCompactor;
pub use compact_go::GoCompactor;
pub use compact_gradle::GradleCompactor;
pub use compact_grep::GrepCompactor;
pub use compact_install::PythonInstallCompactor;
pub use compact_js::{JsBuildCompactor, JsInstallCompactor, JsTestCompactor};
pub use compact_lint::LintCompactor;
pub use compact_ls::LsCompactor;
pub use compact_make::MakeCompactor;
pub use compact_maven::MavenCompactor;
pub use compact_more::{
    AstGrepCompactor, CargoTreeCompactor, CtestCompactor, CurlCompactor, DfCompactor,
    DiffCompactor, DotnetCompactor, DuCompactor, GhCompactor, GlabCompactor, KubectlCompactor,
    MixCompactor, NativeBuildCompactor, PhpTestCompactor, PlaywrightCompactor, PnpmListCompactor,
    PrettierCompactor, PrismaCompactor, RspecCompactor, SbtCompactor, TasklistCompactor,
    ToxCompactor, UnittestCompactor, WcCompactor, WgetCompactor,
};
pub use compact_ops::{
    DockerCompactor, JournalctlCompactor, LogTailCompactor, PsCompactor, SystemctlCompactor,
};
pub use compact_pytest::PytestCompactor;
pub use compact_tree::TreeCompactor;
pub use level::CompressionLevel;
pub use registry::{Registry, Result as CompactResult};

use serde_json::{Map, Value};

/// Tool input map, matching the Go `map[string]any` shape.
pub type ToolInput = Map<String, Value>;

/// Compactor is the single interface all compactors implement.
pub trait Compactor: Send + Sync {
    fn name(&self) -> &'static str;
    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool;
    fn compact(&self, raw: &str, ctx: &Context) -> std::result::Result<String, String>;
}

#[derive(Debug, Clone)]
pub struct Context {
    #[allow(dead_code)]
    pub tool_name: String,
    pub tool_input: ToolInput,
    pub level: CompressionLevel,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            tool_name: String::new(),
            tool_input: ToolInput::new(),
            level: CompressionLevel::DEFAULT,
        }
    }
}

impl Context {
    #[allow(dead_code)]
    pub fn with_command(command: &str) -> Self {
        let mut input = ToolInput::new();
        input.insert("command".to_string(), Value::String(command.to_string()));
        Self {
            tool_name: "Bash".to_string(),
            tool_input: input,
            level: CompressionLevel::DEFAULT,
        }
    }

    /// Scale a level-2 default for the current compression level.
    pub fn limit(&self, default_at_level_2: usize) -> usize {
        self.level.scale(default_at_level_2)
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
