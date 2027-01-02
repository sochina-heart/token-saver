use super::compact_git_listing::git_listing_keeps_raw_output;
use super::compact_git_status::git_status_keeps_raw_output;
use super::json_out::{looks_like_json_text, minify_json, truncate_json_array};
use super::level::{
    keeps_yaml_output, logical_line_count, normalize_output, protects_file_body,
    truncate_unmatched, truncate_unmatched_chars, wants_json_compaction, CompressionLevel,
};
use super::*;

/// Registry holds ordered list of compactors. First match wins.
pub struct Registry {
    compactors: Vec<Box<dyn Compactor>>,
    level: CompressionLevel,
}

impl Registry {
    pub fn new(compactors: Vec<Box<dyn Compactor>>) -> Self {
        Self {
            compactors,
            level: CompressionLevel::DEFAULT,
        }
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
            Box::new(MavenCompactor::mvn()),
            Box::new(MavenCompactor::mvnd()),
            Box::new(GradleCompactor),
            Box::new(CargoCompactor),
            Box::new(PytestCompactor),
            Box::new(GoCompactor),
            Box::new(JsTestCompactor),
            Box::new(JsBuildCompactor),
            Box::new(MakeCompactor),
            Box::new(LintCompactor),
            Box::new(PythonInstallCompactor),
            Box::new(JsInstallCompactor),
            Box::new(JournalctlCompactor),
            Box::new(SystemctlCompactor),
            Box::new(DockerCompactor),
            Box::new(PsCompactor),
            Box::new(LogTailCompactor),
            Box::new(CargoTreeCompactor),
            Box::new(GhCompactor),
            Box::new(GlabCompactor),
            Box::new(CurlCompactor),
            Box::new(WgetCompactor),
            Box::new(DfCompactor),
            Box::new(DuCompactor),
            Box::new(KubectlCompactor),
            Box::new(PnpmListCompactor),
            Box::new(DiffCompactor),
            Box::new(WcCompactor),
            Box::new(AstGrepCompactor),
            Box::new(PlaywrightCompactor),
            Box::new(UnittestCompactor),
            Box::new(PhpTestCompactor),
            Box::new(RspecCompactor),
            Box::new(CtestCompactor),
            Box::new(ToxCompactor),
            Box::new(DotnetCompactor),
            Box::new(NativeBuildCompactor),
            Box::new(PrettierCompactor),
            Box::new(PrismaCompactor),
            Box::new(TasklistCompactor),
            Box::new(SbtCompactor),
            Box::new(MixCompactor),
        ])
    }

    pub fn with_level(mut self, level: CompressionLevel) -> Self {
        self.level = level;
        self
    }

    pub fn level(&self) -> CompressionLevel {
        self.level
    }

    /// Compact tries each compactor in order. First match wins.
    /// On error or panic → passthrough with warning log.
    pub fn compact(&self, tool_name: &str, tool_input: &ToolInput, raw: &str) -> Result {
        let guarded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if self.level.is_off() {
                return passthrough(raw, "level_off");
            }
            if tool_name == "Bash" {
                let cmd = super::match_cmd::extract_command_str(tool_input);
                if super::compound::command_uses_rtk(cmd) || super::match_cmd::unwraps_to_rtk(cmd) {
                    return passthrough(raw, "rtk");
                }
            }

            let ctx = Context {
                tool_name: tool_name.to_string(),
                tool_input: tool_input.clone(),
                level: self.level,
            };
            if let Some(res) = self.compact_with_known(tool_name, tool_input, raw, &ctx) {
                return res;
            }
            if let Some(res) = self.compact_compound(tool_name, tool_input, raw) {
                return res;
            }

            self.compact_unmatched(tool_name, tool_input, raw)
        }));
        match guarded {
            Ok(res) => res,
            Err(_) => {
                eprintln!("compactor panicked (passthrough)");
                error_fallback(raw, "compact")
            }
        }
    }

    fn compact_with_known(
        &self,
        tool_name: &str,
        tool_input: &ToolInput,
        raw: &str,
        ctx: &Context,
    ) -> Option<Result> {
        for c in &self.compactors {
            let guarded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if !c.matches(tool_name, tool_input) {
                    return None;
                }
                Some(c.compact(raw, ctx))
            }));
            match guarded {
                Ok(None) => continue,
                Err(_) => {
                    eprintln!("compactor {} panicked (passthrough)", c.name());
                    return Some(error_fallback(raw, c.name()));
                }
                Ok(Some(Err(err))) => {
                    eprintln!("compactor {} error: {} (passthrough)", c.name(), err);
                    return Some(error_fallback(raw, c.name()));
                }
                Ok(Some(Ok(mut out))) => {
                    if out.len() > raw.len() {
                        out = raw.to_string();
                    }
                    let changed = out != raw;
                    return Some(Result {
                        output: out,
                        compactor_name: c.name().to_string(),
                        changed,
                        passthrough_reason: String::new(),
                    });
                }
            }
        }
        None
    }

    fn compact_compound(
        &self,
        tool_name: &str,
        tool_input: &ToolInput,
        raw: &str,
    ) -> Option<Result> {
        if tool_name != "Bash" {
            return None;
        }
        let cmd = super::match_cmd::extract_command_str(tool_input);
        let plan = super::compound::parse_compound_command(cmd)?;
        let split = super::compound::split_compound_output(raw, &plan.markers)?;

        let mut out = String::with_capacity(raw.len());
        let mut changed = false;
        for (i, seg_cmd) in plan.commands.iter().enumerate() {
            let chunk = &split.chunks[i];
            let mut seg_input = tool_input.clone();
            seg_input.insert("command".to_string(), Value::String(seg_cmd.clone()));
            let seg_ctx = Context {
                tool_name: tool_name.to_string(),
                tool_input: seg_input,
                level: self.level,
            };
            let seg_res =
                match self.compact_with_known(tool_name, &seg_ctx.tool_input, chunk, &seg_ctx) {
                    Some(res) => res,
                    None => self.compact_unmatched(tool_name, &seg_ctx.tool_input, chunk),
                };
            if seg_res.output != *chunk {
                changed = true;
            }
            out.push_str(&seg_res.output);
            if i < split.separators.len() {
                out.push_str(&split.separators[i]);
            }
        }
        if out.len() > raw.len() {
            return Some(passthrough(raw, "compound_no_gain"));
        }
        Some(Result {
            changed: changed && out != raw,
            output: out,
            compactor_name: "compound".to_string(),
            passthrough_reason: String::new(),
        })
    }

    fn compact_unmatched(&self, tool_name: &str, tool_input: &ToolInput, raw: &str) -> Result {
        if tool_name != "Bash" {
            let reason = if protects_file_body(tool_name, tool_input) {
                "protected_file_body"
            } else {
                "non_bash"
            };
            return passthrough(raw, reason);
        }
        if protects_file_body(tool_name, tool_input) {
            return passthrough(raw, "protected_file_body");
        }
        if git_status_keeps_raw_output(tool_name, tool_input)
            || git_listing_keeps_raw_output(tool_name, tool_input)
            || keeps_yaml_output(tool_input)
        {
            return passthrough(raw, "machine_readable");
        }
        if wants_json_compaction(tool_input, raw) && minify_json(raw).is_some() {
            return compact_json_output(self.level, raw);
        }

        let mut out = raw.to_string();
        let mut name = "passthrough";
        if self.level.normalize_unmatched() {
            let normalized = normalize_output(raw);
            if normalized.len() <= raw.len() && normalized != raw {
                out = normalized;
                name = "normalize";
            }
        }
        if self.level.truncate_unmatched() {
            let truncated = truncate_unmatched(&out, self.level);
            if truncated.len() <= raw.len() && truncated != out {
                out = truncated;
                name = "truncate";
            } else if logical_line_count(&out) <= self.level.unmatched_min_lines() {
                let truncated = truncate_unmatched_chars(&out, self.level);
                if truncated.len() <= raw.len() && truncated != out {
                    out = truncated;
                    name = "truncate";
                }
            }
        }
        if out.len() > raw.len() {
            return passthrough(raw, unmatched_passthrough_reason(tool_input, raw));
        }
        Result {
            changed: out != raw,
            output: out,
            compactor_name: name.to_string(),
            passthrough_reason: if name == "passthrough" {
                unmatched_passthrough_reason(tool_input, raw).to_string()
            } else {
                String::new()
            },
        }
    }
}

fn unmatched_passthrough_reason(tool_input: &ToolInput, raw: &str) -> &'static str {
    if wants_json_compaction(tool_input, raw) && minify_json(raw).is_none() {
        "json/invalid"
    } else {
        "unmatched_short"
    }
}

fn compact_json_output(level: CompressionLevel, raw: &str) -> Result {
    let Some(minified) = minify_json(raw) else {
        return passthrough(raw, "json/invalid");
    };
    let mut out = minified;
    if level.truncate_unmatched() {
        if let Some(truncated) = truncate_json_array(&out, level) {
            out = truncated;
        }
    }
    if out.len() >= raw.len() || (out == raw) {
        return passthrough(raw, "json/no_savings");
    }
    if !looks_like_json_text(&out) || serde_json::from_str::<serde_json::Value>(out.trim()).is_err()
    {
        return passthrough(raw, "json/invalid");
    }
    Result {
        changed: true,
        output: out,
        compactor_name: "json".to_string(),
        passthrough_reason: String::new(),
    }
}

fn passthrough(raw: &str, reason: &str) -> Result {
    Result {
        output: raw.to_string(),
        compactor_name: "passthrough".to_string(),
        changed: false,
        passthrough_reason: reason.to_string(),
    }
}

fn error_fallback(raw: &str, compactor: &str) -> Result {
    Result {
        output: raw.to_string(),
        compactor_name: format!("{}/error", compactor),
        changed: false,
        passthrough_reason: String::new(),
    }
}

/// Result is what the registry returns after attempting compaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Result {
    pub output: String,
    pub compactor_name: String,
    pub changed: bool,
    pub passthrough_reason: String,
}
