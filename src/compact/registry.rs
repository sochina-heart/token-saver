use super::*;

/// Registry holds ordered list of compactors. First match wins.
pub struct Registry {
    compactors: Vec<Box<dyn Compactor>>,
}

impl Registry {
    pub fn new(compactors: Vec<Box<dyn Compactor>>) -> Self {
        Self { compactors }
    }

    pub fn default_registry() -> Self {
        Self::new(vec![
            Box::new(GitStatusCompactor),
            Box::new(GitDiffCompactor),
            Box::new(GitShowCompactor),
            Box::new(GitLogCompactor),
            Box::new(GitBranchCompactor),
            Box::new(GitReflogCompactor),
            Box::new(GitStashCompactor),
            Box::new(LsCompactor),
            Box::new(GrepCompactor),
            Box::new(FindCompactor),
            Box::new(TreeCompactor),
        ])
    }

    /// Compact tries each compactor in order. First match wins.
    /// On error → passthrough with warning log.
    pub fn compact(&self, tool_name: &str, tool_input: &ToolInput, raw: &str) -> Result {
        let ctx = Context {
            tool_name: tool_name.to_string(),
            tool_input: tool_input.clone(),
        };
        for c in &self.compactors {
            if !c.matches(tool_name, tool_input) {
                continue;
            }
            match c.compact(raw, &ctx) {
                Err(err) => {
                    eprintln!("compactor {} error: {} (passthrough)", c.name(), err);
                    return Result {
                        output: raw.to_string(),
                        compactor_name: format!("{}/error", c.name()),
                        changed: false,
                    };
                }
                Ok(mut out) => {
                    if out.len() > raw.len() {
                        out = raw.to_string();
                    }
                    let changed = out != raw;
                    return Result {
                        output: out,
                        compactor_name: c.name().to_string(),
                        changed,
                    };
                }
            }
        }
        Result {
            output: raw.to_string(),
            compactor_name: "passthrough".to_string(),
            changed: false,
        }
    }
}

/// Result is what the registry returns after attempting compaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Result {
    pub output: String,
    pub compactor_name: String,
    pub changed: bool,
}
