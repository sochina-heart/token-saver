use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct ChildGuard {
    child: Child,
    _stderr: Option<BufReader<ChildStderr>>,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct TempDir {
    path: PathBuf,
    cleanup: PathBuf,
}

impl TempDir {
    fn new(path: PathBuf, cleanup: PathBuf) -> Self {
        Self { path, cleanup }
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.cleanup);
    }
}

fn temp_home(name: &str) -> TempDir {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "token-saver-rotate-{}-{}-{}",
        name,
        std::process::id(),
        unique
    ));
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    TempDir::new(home, root)
}

fn log_dir(home: &Path) -> PathBuf {
    home.join(".cache/token-saver")
}

fn current_log(home: &Path) -> PathBuf {
    log_dir(home).join("proxy.jsonl")
}

fn archive_log(home: &Path, index: usize) -> PathBuf {
    log_dir(home).join(format!("proxy.jsonl.{index}"))
}

fn write_config(dir: &Path, upstream: &str) -> String {
    let path = dir.join("config.json");
    std::fs::write(&path, format!(r#"{{"level":2,"upstream":"{}"}}"#, upstream)).unwrap();
    path.to_string_lossy().into_owned()
}

struct TestUpstream {
    port: u16,
}

impl TestUpstream {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for _ in 0..40 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = read_http_request(&mut stream);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                );
            }
        });
        Self { port }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn read_http_request(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_bytes(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = std::str::from_utf8(&buf[..header_end]).ok()?;
    let content_length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                value.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while buf.len() < header_end + content_length {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn http_request(port: u16, method: &str, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        method,
        path,
        body.len(),
        body
    );
    stream.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).unwrap();
    out
}

fn wait_for_health(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
            let _ = stream
                .write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            let mut out = String::new();
            if stream.read_to_string(&mut out).is_ok() && out.contains("\"status\":\"ok\"") {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("proxy on port {} did not become healthy", port);
}

fn start_proxy(home: &Path, upstream: &str) -> (ChildGuard, u16) {
    let dir = home.parent().unwrap();
    let config = write_config(dir, upstream);
    let mut child = Command::new(env!("CARGO_BIN_EXE_token-saver"))
        .args(["--config", &config, "--port", "0"])
        .env("HOME", home)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().expect("piped stderr");
    let mut reader = BufReader::<ChildStderr>::new(stderr);
    let mut logs = String::new();
    let port = loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("read proxy stderr");
        if n == 0 {
            let _ = child.wait();
            panic!("proxy exited before listening:\n{}", logs);
        }
        logs.push_str(&line);
        if let Some((_, addr)) = line.rsplit_once("token-saver listening on ") {
            if let Some(port) = addr
                .trim()
                .rsplit(':')
                .next()
                .and_then(|p| p.parse::<u16>().ok())
            {
                break port;
            }
        }
    };
    wait_for_health(port);
    (
        ChildGuard {
            child,
            _stderr: Some(reader),
        },
        port,
    )
}

fn post_tool(port: u16) {
    let body = serde_json::json!({
        "model": "gpt-5.4",
        "input": [
            {"type": "function_call", "call_id": "c1", "name": "exec_command",
             "arguments": serde_json::json!({"cmd": "git status"}).to_string()},
            {"type": "function_call_output", "call_id": "c1", "output": "ok\n"}
        ]
    })
    .to_string();
    let resp = http_request(port, "POST", "/v1/responses", &body);
    assert!(resp.starts_with("HTTP/1.1 200"), "{}", resp);
}

fn sample_entry() -> String {
    r#"{"ts":1700000000,"path":"/v1/responses","tool_results":[{"tool_use_id":"a","tool_name":"Bash","input_summary":"git status","original_chars":400,"compacted_chars":100,"saving_pct":75,"compactor":"git_status"}],"total_original_chars":400,"total_compacted_chars":100,"total_saving_pct":75,"level":2}"#.to_string()
}

#[test]
fn write_rotates_when_current_log_reaches_8mb() {
    let home = temp_home("write-rotate");
    let dir = log_dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    let current = current_log(&home);
    std::fs::write(&current, vec![b'y'; 8 * 1024 * 1024 - 20]).unwrap();
    let upstream = TestUpstream::start();
    let (_guard, port) = start_proxy(&home, &upstream.url());
    assert!(!archive_log(&home, 1).exists());
    post_tool(port);
    assert!(archive_log(&home, 1).exists());
    assert_eq!(std::fs::metadata(&current).unwrap().len(), 0);
    post_tool(port);
    assert!(std::fs::metadata(&current).unwrap().len() > 0);
}

#[test]
fn second_rotation_shifts_existing_archives() {
    let home = temp_home("second-rotate");
    let dir = log_dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(archive_log(&home, 1), "old\n").unwrap();
    std::fs::write(current_log(&home), vec![b'z'; 8 * 1024 * 1024]).unwrap();
    let upstream = TestUpstream::start();
    let (_guard, _port) = start_proxy(&home, &upstream.url());
    assert_eq!(
        std::fs::read_to_string(archive_log(&home, 2)).unwrap(),
        "old\n"
    );
    assert_eq!(
        std::fs::metadata(archive_log(&home, 1)).unwrap().len(),
        8 * 1024 * 1024
    );
    assert_eq!(std::fs::metadata(current_log(&home)).unwrap().len(), 0);
}

#[test]
fn prune_deletes_archives_older_than_14_days_and_truncates_stale_current() {
    let home = temp_home("age-prune");
    let dir = log_dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(archive_log(&home, 1), format!("{}\n", sample_entry())).unwrap();
    std::fs::write(current_log(&home), format!("{}\n", sample_entry())).unwrap();
    let stale = SystemTime::now() - Duration::from_secs(15 * 24 * 60 * 60);
    for path in [archive_log(&home, 1), current_log(&home)] {
        let file = std::fs::File::open(&path).unwrap();
        file.set_modified(stale).unwrap();
    }
    let upstream = TestUpstream::start();
    let (_guard, _port) = start_proxy(&home, &upstream.url());
    assert!(!archive_log(&home, 1).exists());
    assert_eq!(std::fs::read_to_string(current_log(&home)).unwrap(), "");
}

#[test]
fn prune_drops_oldest_archives_when_total_exceeds_64mb() {
    let home = temp_home("size-prune");
    let dir = log_dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    for index in 1..=9 {
        std::fs::write(archive_log(&home, index), vec![b'a'; 8 * 1024 * 1024]).unwrap();
    }
    std::fs::write(current_log(&home), format!("{}\n", sample_entry())).unwrap();
    let upstream = TestUpstream::start();
    let (_guard, _port) = start_proxy(&home, &upstream.url());
    let mut total = 0u64;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("proxy.jsonl"))
        {
            total += std::fs::metadata(path).unwrap().len();
        }
    }
    assert!(total <= 64 * 1024 * 1024, "total {}", total);
    assert!(std::fs::metadata(current_log(&home)).unwrap().len() > 0);
    assert!(!archive_log(&home, 9).exists());
}

#[test]
fn logs_are_not_trimmed_by_entry_count() {
    let home = temp_home("no-count-cap");
    let dir = log_dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    let body = format!("{}\n", sample_entry()).repeat(600);
    std::fs::write(current_log(&home), &body).unwrap();
    let upstream = TestUpstream::start();
    let (_guard, _port) = start_proxy(&home, &upstream.url());
    let lines = std::fs::read_to_string(current_log(&home))
        .unwrap()
        .lines()
        .count();
    assert_eq!(lines, 600);
}

#[cfg(unix)]
#[test]
fn rotated_logs_keep_private_unix_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let home = temp_home("rotate-perms");
    let dir = log_dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(current_log(&home), vec![b'x'; 8 * 1024 * 1024]).unwrap();
    let upstream = TestUpstream::start();
    let (_guard, port) = start_proxy(&home, &upstream.url());
    post_tool(port);
    let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
    let current_mode = std::fs::metadata(current_log(&home))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let archive_mode = std::fs::metadata(archive_log(&home, 1))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);
    assert_eq!(current_mode, 0o600);
    assert_eq!(archive_mode, 0o600);
}
