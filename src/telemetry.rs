use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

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
    #[serde(
        rename = "passthrough_reason",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub passthrough_reason: String,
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
    file_bytes: u64,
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

const ROTATE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_AGE_SECS: u64 = 14 * 24 * 60 * 60;

pub fn log_path() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home)
            .join(".cache")
            .join("token-saver")
            .join("proxy.jsonl"),
        _ => PathBuf::from(".cache/token-saver/proxy.jsonl"),
    }
}

fn archive_path(index: usize) -> PathBuf {
    let current = log_path();
    let name = current
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("proxy.jsonl");
    current.with_file_name(format!("{name}.{index}"))
}

fn archive_indexes() -> Vec<usize> {
    let current = log_path();
    let Some(dir) = current.parent() else {
        return Vec::new();
    };
    let prefix = format!(
        "{}.",
        current
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or("proxy.jsonl")
    );
    let mut indexes = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return indexes;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(suffix) = name.strip_prefix(&prefix) else {
            continue;
        };
        if let Ok(index) = suffix.parse::<usize>() {
            if index > 0 {
                indexes.push(index);
            }
        }
    }
    indexes.sort_unstable();
    indexes
}

fn log_files_oldest_first() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = archive_indexes()
        .into_iter()
        .rev()
        .map(archive_path)
        .collect();
    files.push(log_path());
    files
}

fn file_size(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn file_age_secs(path: &Path) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let modified = modified.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(now.saturating_sub(modified))
}

fn total_log_bytes() -> u64 {
    log_files_oldest_first()
        .iter()
        .map(|path| file_size(path))
        .sum()
}

fn prune_logs() {
    for index in archive_indexes() {
        let path = archive_path(index);
        if file_age_secs(&path).unwrap_or(0) > MAX_AGE_SECS {
            let _ = fs::remove_file(&path);
        }
    }
    let current = log_path();
    if current.exists() && file_age_secs(&current).unwrap_or(0) > MAX_AGE_SECS {
        let _ = open_private_log(&current, true);
    }
    while total_log_bytes() > MAX_TOTAL_BYTES {
        let Some(oldest) = archive_indexes().into_iter().max() else {
            break;
        };
        if fs::remove_file(archive_path(oldest)).is_err() {
            break;
        }
    }
}

fn rotate_logs() -> std::io::Result<()> {
    let current = log_path();
    if let Some(dir) = current.parent() {
        ensure_private_dir(dir)?;
    }
    let mut indexes = archive_indexes();
    indexes.sort_unstable();
    for index in indexes.into_iter().rev() {
        fs::rename(archive_path(index), archive_path(index + 1))?;
    }
    if current.exists() {
        let archived = archive_path(1);
        fs::rename(&current, &archived)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&archived, fs::Permissions::from_mode(0o600));
        }
    }
    open_private_log(&current, false)?;
    prune_logs();
    Ok(())
}

fn read_entries_from(path: &Path, entries: &mut Vec<Entry>) -> Result<(), String> {
    let text = match fs::read_to_string(path) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("cannot read {}: {}", path.display(), e)),
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<Entry>(line) {
            entries.push(entry);
        }
    }
    Ok(())
}

pub fn load_entries() -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for path in log_files_oldest_first() {
        read_entries_from(&path, &mut entries)?;
    }
    Ok(entries)
}

pub fn reset_log() -> Result<(), String> {
    let path = log_path();
    if let Some(dir) = path.parent() {
        ensure_private_dir(dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    }
    open_private_log(&path, true).map_err(|e| format!("cannot reset {}: {}", path.display(), e))?;
    for index in archive_indexes() {
        let archive = archive_path(index);
        fs::remove_file(&archive)
            .map_err(|e| format!("cannot reset {}: {}", archive.display(), e))?;
    }
    Ok(())
}

impl Logger {
    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self {
            inner: Mutex::new(Inner {
                file: None,
                file_bytes: 0,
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
        prune_logs();
        if file_size(&path) >= ROTATE_BYTES {
            let _ = rotate_logs();
        }

        let file = match open_private_log(&path, false) {
            Ok(f) => Some(f),
            Err(e) => {
                eprintln!("warning: cannot open log file {}: {}", path.display(), e);
                None
            }
        };
        let file_bytes = file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .map(|m| m.len())
            .unwrap_or(0);

        Self {
            inner: Mutex::new(Inner {
                file,
                file_bytes,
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
        if inner.file.is_none() {
            inner.file = open_private_log(&log_path(), false).ok();
            inner.file_bytes = inner
                .file
                .as_ref()
                .and_then(|file| file.metadata().ok())
                .map(|meta| meta.len())
                .unwrap_or(0);
        }
        let mut wrote = false;
        let mut line_bytes = 0u64;
        if let Some(file) = inner.file.as_mut() {
            if let Ok(line) = serde_json::to_string(e) {
                line_bytes = line.len() as u64 + 1;
                wrote = file.write_all(line.as_bytes()).is_ok()
                    && file.write_all(b"\n").is_ok()
                    && file.flush().is_ok();
                if !wrote {
                    inner.file_bytes = file.metadata().ok().map(|meta| meta.len()).unwrap_or(0);
                }
            }
        }
        if !wrote {
            return;
        }
        inner.file_bytes = inner.file_bytes.saturating_add(line_bytes);
        if inner.file_bytes < ROTATE_BYTES {
            return;
        }
        inner.file = None;
        if rotate_logs().is_err() {
            inner.file = open_private_log(&log_path(), false).ok();
            inner.file_bytes = inner
                .file
                .as_ref()
                .and_then(|file| file.metadata().ok())
                .map(|meta| meta.len())
                .unwrap_or(0);
            return;
        }
        inner.file = open_private_log(&log_path(), false).ok();
        inner.file_bytes = inner
            .file
            .as_ref()
            .and_then(|file| file.metadata().ok())
            .map(|meta| meta.len())
            .unwrap_or(0);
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

    #[test]
    fn old_log_defaults_missing_passthrough_reason() {
        let old = r#"{"ts":123,"path":"/v1/responses","tool_results":[{"tool_use_id":"a","tool_name":"Bash","input_summary":"git status","original_chars":400,"compacted_chars":100,"saving_pct":75,"compactor":"passthrough"}],"total_original_chars":400,"total_compacted_chars":400,"total_saving_pct":0,"level":2}"#;
        let parsed: Entry = serde_json::from_str(old).unwrap();
        assert_eq!(parsed.tool_results[0].passthrough_reason, "");
        let value = serde_json::to_value(&parsed.tool_results[0]).unwrap();
        assert!(value.get("passthrough_reason").is_none());
    }
}
