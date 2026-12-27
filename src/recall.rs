use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

const MAX_ENTRIES: usize = 500;
static STORE_LOCK: Mutex<()> = Mutex::new(());
const KEEP_ENTRIES: usize = 400;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const KEEP_TOTAL_BYTES: u64 = 48 * 1024 * 1024;
const MAX_AGE_SECS: u64 = 14 * 24 * 60 * 60;

#[cfg(test)]
thread_local! {
    static TEST_DIR_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    static AUTO_TEST_DIR: std::cell::RefCell<Option<AutoTestDir>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
struct AutoTestDir(PathBuf);

#[cfg(test)]
impl Drop for AutoTestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
fn auto_test_dir() -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    AUTO_TEST_DIR.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!(
                "token-saver-recall-test-{}-{}",
                std::process::id(),
                n
            ));
            let _ = fs::remove_dir_all(&dir);
            *slot = Some(AutoTestDir(dir));
        }
        slot.as_ref().unwrap().0.clone()
    })
}

#[cfg(test)]
pub fn set_test_dir(dir: Option<PathBuf>) -> Option<PathBuf> {
    TEST_DIR_OVERRIDE.with(|slot| slot.replace(dir))
}

pub fn default_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(dir) = TEST_DIR_OVERRIDE.with(|slot| slot.borrow().clone()) {
        return dir;
    }
    if let Ok(value) = std::env::var("TOKEN_SAVER_RECALL_DIR") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(test)]
    {
        auto_test_dir()
    }
    #[cfg(not(test))]
    match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home)
            .join(".cache")
            .join("token-saver")
            .join("recall"),
        _ => PathBuf::from(".cache/token-saver/recall"),
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn content_id(raw: &str) -> String {
    format!("{:016x}", fnv1a64(raw.as_bytes()))
}

fn salted_id(raw: &str, salt: u32) -> String {
    if salt == 0 {
        content_id(raw)
    } else {
        let mixed = fnv1a64(raw.as_bytes()) ^ (u64::from(salt).wrapping_mul(0x9e3779b97f4a7c15));
        format!("{:016x}", mixed)
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn ensure_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        if let Err(e) = builder.create(dir) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e);
            }
        }
    }
    #[cfg(not(unix))]
    fs::create_dir_all(dir)?;
    Ok(())
}

fn open_new(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn lock_dir(dir: &Path) -> Result<fs::File, String> {
    let path = dir.join(".lock");
    let mut options = fs::OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(&path)
        .map_err(|e| format!("cannot open {}: {}", path.display(), e))?;
    file.lock()
        .map_err(|e| format!("cannot lock {}: {}", path.display(), e))?;
    Ok(file)
}

fn prune(dir: &Path) {
    prune_at(dir, SystemTime::now());
}

fn prune_at(dir: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, usize, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("txt"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let modified = meta.modified().ok()?;
            Some((modified, meta.len() as usize, e.path()))
        })
        .collect();
    files.retain(|(modified, _, path)| {
        let expired = now
            .duration_since(*modified)
            .map(|age| age.as_secs() >= MAX_AGE_SECS)
            .unwrap_or(false);
        !(expired && fs::remove_file(path).is_ok())
    });
    let total: usize = files.iter().map(|(_, len, _)| *len).sum();
    if files.len() <= MAX_ENTRIES && total as u64 <= MAX_TOTAL_BYTES {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    let mut files_left = files.len();
    let mut bytes_left = total;
    for (_, len, path) in files {
        if files_left <= KEEP_ENTRIES && bytes_left <= KEEP_TOTAL_BYTES as usize {
            break;
        }
        if fs::remove_file(path).is_ok() {
            files_left -= 1;
            bytes_left = bytes_left.saturating_sub(len);
        }
    }
}

pub fn purge_in(dir: &Path) -> Result<(usize, usize), String> {
    if !dir.exists() {
        return Ok((0, 0));
    }
    let _process_lock = STORE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _dir_lock = lock_dir(dir)?;
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {}", dir.display(), e))?;
    let mut removed = 0usize;
    let mut bytes = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|x| x.to_str()) != Some("txt") {
            continue;
        }
        let len = entry.metadata().map(|m| m.len() as usize).unwrap_or(0);
        if fs::remove_file(&path).is_ok() {
            removed += 1;
            bytes += len;
        }
    }
    Ok((removed, bytes))
}

pub fn store_in(dir: &Path, raw: &str) -> Result<String, String> {
    let _process_lock = STORE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    ensure_dir(dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let _dir_lock = lock_dir(dir)?;
    // Trim before adding the new entry so the just-written output is never
    // evicted as an oldest tie.
    prune(dir);
    for salt in 0..8u32 {
        let id = salted_id(raw, salt);
        let path = dir.join(format!("{}.txt", id));
        match fs::read_to_string(&path) {
            Ok(existing) if existing == raw => return Ok(id),
            Ok(_) => continue,
            Err(_) => {}
        }
        match open_new(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(raw.as_bytes()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(format!("cannot write {}: {}", path.display(), e));
                }
                return Ok(id);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read_to_string(&path).ok().as_deref() == Some(raw) {
                    return Ok(id);
                }
                continue;
            }
            Err(e) => return Err(format!("cannot create {}: {}", path.display(), e)),
        }
    }
    Err("recall id collision limit reached".to_string())
}

pub fn load_in(dir: &Path, id: &str) -> Result<String, String> {
    let id = id.trim();
    if !valid_id(id) {
        return Err(format!("invalid recall id {:?}", id));
    }
    let path = dir.join(format!("{}.txt", id));
    fs::read_to_string(&path).map_err(|e| format!("recall {} not found: {}", id, e))
}

pub fn store(raw: &str) -> Result<String, String> {
    store_in(&default_dir(), raw)
}

pub fn load(id: &str) -> Result<String, String> {
    load_in(&default_dir(), id)
}

pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!(
            "Show the original tool output stored for a token-saver recall id.\n\nUsage:\n  {} recall <id>\n  {} recall --purge --yes\n\nRecall ids appear in truncated compacted outputs as\n  [token-saver recall: tks recall <id>]",
            crate::invoked_name(),
            crate::invoked_name()
        );
        return 0;
    }
    let mut purge = false;
    let mut yes = false;
    let mut ids: Vec<&str> = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--purge" => purge = true,
            "--yes" => yes = true,
            value if value.starts_with('-') => {
                eprintln!("{}: unknown recall flag {}", crate::invoked_name(), value);
                return 2;
            }
            value => ids.push(value),
        }
    }
    if purge {
        if !ids.is_empty() {
            eprintln!("{}: recall --purge takes no id", crate::invoked_name());
            return 2;
        }
        if !yes {
            eprintln!("{}: recall --purge needs --yes", crate::invoked_name());
            return 2;
        }
        return match purge_in(&default_dir()) {
            Ok((files, bytes)) => {
                println!("Recall archive purged: {} files, {} bytes.", files, bytes);
                0
            }
            Err(e) => {
                eprintln!("{}: {}", crate::invoked_name(), e);
                1
            }
        };
    }
    if yes {
        eprintln!(
            "{}: --yes is only valid with --purge",
            crate::invoked_name()
        );
        return 2;
    }
    if ids.len() != 1 {
        eprintln!("{}: recall needs exactly one id", crate::invoked_name());
        return 2;
    }
    match load(ids[0]) {
        Ok(raw) => {
            let mut out = io::stdout().lock();
            if out.write_all(raw.as_bytes()).is_err() || out.flush().is_err() {
                return 1;
            }
            0
        }
        Err(e) => {
            eprintln!("{}: {}", crate::invoked_name(), e);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir {
        path: PathBuf,
    }

    impl std::ops::Deref for TempDir {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.path
        }
    }

    impl AsRef<Path> for TempDir {
        fn as_ref(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn temp_dir() -> TempDir {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "token-saver-recall-unit-{}-{}",
            std::process::id(),
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        TempDir { path: dir }
    }

    #[test]
    fn content_ids_are_stable_and_distinct() {
        assert_eq!(content_id("hello"), "a430d84680aabd0b");
        assert_eq!(content_id("hello"), content_id("hello"));
        assert_ne!(content_id("hello"), content_id("hello\n"));
        assert_eq!(content_id("").len(), 16);
        assert!(valid_id(&content_id("任意文本")));
        assert!(!valid_id(""));
        assert!(!valid_id("../escape"));
        assert!(!valid_id("xyz"));
        assert!(!valid_id(&"a".repeat(33)));
    }

    #[test]
    fn store_and_load_roundtrip_and_dedupe() {
        let dir = temp_dir();
        let raw = "line 1\nline 2\nno trailing newline";
        let id = store_in(&dir, raw).unwrap();
        assert_eq!(id, content_id(raw));
        assert_eq!(store_in(&dir, raw).unwrap(), id);
        assert_eq!(load_in(&dir, &id).unwrap(), raw);
        assert!(load_in(&dir, "0123456789abcdef").is_err());
        assert!(store_in(&dir, "").is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn salted_id_changes_collision_key() {
        assert_eq!(salted_id("x", 0), content_id("x"));
        assert_ne!(salted_id("x", 1), content_id("x"));
        assert_eq!(salted_id("x", 1).len(), 16);
    }

    #[test]
    fn concurrent_store_same_output_reuses_one_id_and_file() {
        let dir = temp_dir();
        let raw = "shared tool output line\n".repeat(200);
        let ids: Vec<String> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..12)
                .map(|_| scope.spawn(|| store_in(&dir, &raw).unwrap()))
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect()
        });
        let want = content_id(&raw);
        assert!(ids.iter().all(|id| id == &want), "{:?}", ids);
        assert_eq!(load_in(&dir, &want).unwrap(), raw);
        let txt_count = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("txt"))
            .count();
        assert_eq!(txt_count, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_store_distinct_outputs_keeps_every_entry() {
        let dir = temp_dir();
        let raws: Vec<String> = (0..32)
            .map(|i| format!("concurrent output {}\n{}", i, "x".repeat(i * 17)))
            .collect();
        std::thread::scope(|scope| {
            let handles: Vec<_> = raws
                .iter()
                .map(|raw| scope.spawn(|| store_in(&dir, raw).unwrap()))
                .collect();
            for handle in handles {
                handle.join().unwrap();
            }
        });
        for raw in &raws {
            let id = content_id(raw);
            assert_eq!(load_in(&dir, &id).unwrap(), *raw);
        }
        let txt_count = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("txt"))
            .count();
        assert_eq!(txt_count, raws.len());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_existing_file_uses_next_salt_without_losing_original() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let raw = "complete original output";
        let base_id = content_id(raw);
        fs::write(dir.join(format!("{}.txt", base_id)), "partial").unwrap();
        let got = store_in(&dir, raw).unwrap();
        assert_ne!(got, base_id);
        assert_eq!(got.len(), 16);
        assert_eq!(load_in(&dir, &got).unwrap(), raw);
        assert_eq!(
            fs::read_to_string(dir.join(format!("{}.txt", base_id))).unwrap(),
            "partial"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_trims_entries_to_keep_limit() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        for i in 0..(MAX_ENTRIES + 5) {
            fs::write(dir.join(format!("{:016x}.txt", i)), "x").unwrap();
        }
        prune(&dir);
        let left = fs::read_dir(&dir).unwrap().count();
        assert_eq!(left, KEEP_ENTRIES);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_expires_entries_after_ttl() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("0000000000000001.txt"), "old").unwrap();
        fs::write(dir.join("0000000000000002.txt"), "old").unwrap();
        let now = SystemTime::now();
        prune_at(&dir, now);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        let future = now + std::time::Duration::from_secs(MAX_AGE_SECS + 1);
        prune_at(&dir, future);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn purge_removes_only_txt_entries_and_reports_totals() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("aaaaaaaaaaaaaaaa.txt"), "one").unwrap();
        fs::write(dir.join("bbbbbbbbbbbbbbbb.txt"), "three").unwrap();
        fs::write(dir.join(".lock"), "").unwrap();
        fs::write(dir.join("keep.json"), "{}").unwrap();
        let (files, bytes) = purge_in(&dir).unwrap();
        assert_eq!(files, 2);
        assert_eq!(bytes, 8);
        assert!(!dir.join("aaaaaaaaaaaaaaaa.txt").exists());
        assert!(!dir.join("bbbbbbbbbbbbbbbb.txt").exists());
        assert!(dir.join(".lock").exists());
        assert!(dir.join("keep.json").exists());
        assert_eq!(purge_in(&dir).unwrap(), (0, 0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn purge_missing_dir_is_noop() {
        let dir = temp_dir();
        assert_eq!(purge_in(&dir).unwrap(), (0, 0));
        assert!(!dir.exists());
    }

    #[test]
    fn cli_rejects_unsafe_purge_forms_and_unknown_flags() {
        let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(run(&args(&["--purge"])), 2);
        assert_eq!(run(&args(&["--purge", "abc", "--yes"])), 2);
        assert_eq!(run(&args(&["--yes", "abc"])), 2);
        assert_eq!(run(&args(&["--nope", "abc"])), 2);
        assert_eq!(run(&args(&[])), 2);
    }
}
