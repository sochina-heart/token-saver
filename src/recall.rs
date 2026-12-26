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

pub fn default_dir() -> PathBuf {
    if let Ok(value) = std::env::var("TOKEN_SAVER_RECALL_DIR") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("token-saver-recall-test-{}", std::process::id()))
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
            "Show the original tool output stored for a token-saver recall id.\n\nUsage:\n  {} recall <id>\n\nRecall ids appear in truncated compacted outputs as\n  [token-saver recall: tks recall <id>]",
            crate::invoked_name()
        );
        return 0;
    }
    if args.len() != 1 {
        eprintln!("{}: recall needs exactly one id", crate::invoked_name());
        return 2;
    }
    match load(&args[0]) {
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

    fn temp_dir() -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "token-saver-recall-unit-{}-{}",
            std::process::id(),
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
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
}
