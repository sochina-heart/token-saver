use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolResult {
    #[serde(rename = "tool_use_id")]
    pub tool_use_id: String,
    #[serde(rename = "tool_name")]
    pub tool_name: String,
    #[serde(rename = "input_summary")]
    pub input_summary: String,
    #[serde(rename = "original_chars")]
    pub original_chars: usize,
    #[serde(rename = "compacted_chars")]
    pub compacted_chars: usize,
    #[serde(rename = "saving_pct")]
    pub saving_pct: i64,
    #[serde(rename = "compactor")]
    pub compactor: String,
    #[serde(
        rename = "file_path",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub file_path: String,
    #[serde(
        rename = "read_range",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub read_range: Option<ReadRange>,
    #[serde(
        rename = "recall_id",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub recall_id: String,
    #[serde(
        rename = "recall_error",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub recall_error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReadRange {
    #[serde(rename = "from", default, skip_serializing_if = "is_zero")]
    pub from: i64,
    #[serde(rename = "to", default, skip_serializing_if = "is_zero")]
    pub to: i64,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Entry {
    #[serde(rename = "ts")]
    pub timestamp: i64,
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "tool_results")]
    pub tool_results: Vec<ToolResult>,
    #[serde(rename = "total_original_chars")]
    pub total_original: usize,
    #[serde(rename = "total_compacted_chars")]
    pub total_compacted: usize,
    #[serde(rename = "total_saving_pct")]
    pub total_saving_pct: i64,
    #[serde(rename = "turn_index", default, skip_serializing_if = "is_zero_i64")]
    pub turn_index: i64,
    #[serde(rename = "level")]
    pub level: u8,
    #[serde(rename = "cwd", default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    #[serde(rename = "prompt_tokens", default, skip_serializing_if = "is_zero_u64")]
    pub prompt_tokens: u64,
    #[serde(rename = "cached_tokens", default, skip_serializing_if = "is_zero_u64")]
    pub cached_tokens: u64,
    #[serde(rename = "cache_hit_pct", default, skip_serializing_if = "is_zero_i64")]
    pub cache_hit_pct: i64,
    #[serde(rename = "rewritten", default, skip_serializing_if = "is_false")]
    pub rewritten: bool,
    #[serde(
        rename = "rewrite_saved_chars",
        default,
        skip_serializing_if = "is_zero_usize"
    )]
    pub rewrite_saved_chars: usize,
    #[serde(rename = "history_frozen", default, skip_serializing_if = "is_false")]
    pub history_frozen: bool,
    #[serde(rename = "cache_bypassed", default, skip_serializing_if = "is_false")]
    pub cache_bypassed: bool,
    #[serde(rename = "below_threshold", default, skip_serializing_if = "is_false")]
    pub below_threshold: bool,
    #[serde(rename = "rewrite_failed", default, skip_serializing_if = "is_false")]
    pub rewrite_failed: bool,
    #[serde(skip)]
    pub session_key: String,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

pub struct Logger {
    inner: Mutex<Inner>,
}

struct Inner {
    file: Option<File>,
    captured: Option<Vec<Entry>>,
}

fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        if let Err(e) = builder.create(dir) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e);
            }
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    Ok(())
}

fn open_private_log(path: &Path, truncate: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).write(true);
    if truncate {
        options.truncate(true);
    } else {
        options.append(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    Ok(file)
}

pub fn log_path() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home)
            .join(".cache")
            .join("token-saver")
            .join("proxy.jsonl"),
        _ => PathBuf::from(".cache/token-saver/proxy.jsonl"),
    }
}

pub fn load_entries() -> Result<Vec<Entry>, String> {
    let path = log_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {}", path.display(), e)),
    };
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<Entry>(line) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

pub fn reset_log() -> Result<(), String> {
    let path = log_path();
    if let Some(dir) = path.parent() {
        ensure_private_dir(dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    }
    open_private_log(&path, true).map_err(|e| format!("cannot reset {}: {}", path.display(), e))?;
    Ok(())
}

impl Logger {
    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self {
            inner: Mutex::new(Inner {
                file: None,
                captured: Some(Vec::new()),
            }),
        }
    }

    #[cfg(test)]
    pub fn captured(&self) -> Vec<Entry> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .captured
            .clone()
            .unwrap_or_default()
    }

    pub fn new() -> Self {
        let path = log_path();
        if let Some(dir) = path.parent() {
            let _ = ensure_private_dir(dir);
        }

        let file = match open_private_log(&path, false) {
            Ok(f) => Some(f),
            Err(e) => {
                eprintln!("warning: cannot open log file {}: {}", path.display(), e);
                None
            }
        };

        Self {
            inner: Mutex::new(Inner {
                file,
                captured: None,
            }),
        }
    }

    pub fn log(&self, e: &Entry) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(buf) = inner.captured.as_mut() {
            buf.push(e.clone());
            return;
        }
        if let Some(file) = inner.file.as_mut() {
            if let Ok(line) = serde_json::to_string(e) {
                let _ = file.write_all(line.as_bytes());
                let _ = file.write_all(b"\n");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_cwd_and_old_log_compatibility() {
        let mut entry = Entry {
            timestamp: 1,
            path: "/v1/responses".to_string(),
            cwd: "/repo".to_string(),
            ..Entry::default()
        };
        let value = serde_json::to_value(&entry).unwrap();
        assert_eq!(value["cwd"], "/repo");
        entry.cwd.clear();
        let value = serde_json::to_value(&entry).unwrap();
        assert!(value.get("cwd").is_none());

        let old = r#"{"ts":123,"path":"/v1/responses","tool_results":[{"tool_use_id":"a","tool_name":"Bash","input_summary":"git status","original_chars":400,"compacted_chars":100,"saving_pct":75,"compactor":"git_status"}],"total_original_chars":400,"total_compacted_chars":100,"total_saving_pct":75,"level":2}"#;
        let parsed: Entry = serde_json::from_str(old).unwrap();
        assert_eq!(parsed.cwd, "");
        assert_eq!(parsed.turn_index, 0);
        assert_eq!(parsed.tool_results.len(), 1);
        assert_eq!(parsed.tool_results[0].file_path, "");
        assert!(parsed.tool_results[0].read_range.is_none());
        assert_eq!(parsed.tool_results[0].recall_id, "");
        assert_eq!(parsed.tool_results[0].recall_error, "");
    }

    #[test]
    fn old_log_defaults_new_cache_guard_fields() {
        let old = r#"{"ts":123,"path":"/v1/responses","tool_results":[{"tool_use_id":"a","tool_name":"Bash","input_summary":"git status","original_chars":400,"compacted_chars":100,"saving_pct":75,"compactor":"git_status"}],"total_original_chars":400,"total_compacted_chars":100,"total_saving_pct":75,"level":2}"#;
        let parsed: Entry = serde_json::from_str(old).unwrap();
        assert!(!parsed.rewritten);
        assert_eq!(parsed.rewrite_saved_chars, 0);
        assert!(!parsed.history_frozen);
        assert!(!parsed.cache_bypassed);
        assert!(!parsed.below_threshold);
        assert!(!parsed.rewrite_failed);
        assert_eq!(parsed.session_key, "");
    }
}
