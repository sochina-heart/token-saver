use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.cleanup);
    }
}

fn temp_dir_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "token-saver-{}-{}-{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn temp_dir(name: &str) -> TempDir {
    let dir = temp_dir_path(name);
    TempDir::new(dir.clone(), dir)
}

fn temp_home(name: &str) -> TempDir {
    let root = temp_dir_path(name);
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    TempDir::new(home, root)
}

fn write_config(dir: &Path, level: i64, upstream: &str) -> String {
    let path = dir.join("config.json");
    std::fs::write(
        &path,
        format!(r#"{{"level":{},"upstream":"{}"}}"#, level, upstream),
    )
    .unwrap();
    path.to_string_lossy().into_owned()
}

struct TestUpstream {
    port: u16,
    bodies: Arc<Mutex<Vec<String>>>,
}

impl TestUpstream {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let captured = bodies.clone();
        std::thread::spawn(move || {
            for _ in 0..20 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                if let Some(body) = read_http_request(&mut stream) {
                    captured.lock().unwrap().push(body);
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                );
            }
        });
        Self { port, bodies }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn forwarded_output(&self, index: usize) -> String {
        let bodies = self.bodies.lock().unwrap();
        let body = bodies.get(index).unwrap_or_else(|| {
            panic!(
                "upstream request {} missing; captured {}",
                index,
                bodies.len()
            )
        });
        forwarded_output(body)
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
    let end = buf.len().min(header_end + content_length);
    String::from_utf8(buf[header_end..end].to_vec()).ok()
}

fn forwarded_output(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).expect("forwarded request is JSON");
    let output = &v["input"][1]["output"];
    output
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| output[0]["text"].as_str().unwrap_or("").to_string())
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

fn wait_for_health(port: u16) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
            let _ = stream
                .write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            let mut out = String::new();
            if stream.read_to_string(&mut out).is_ok() && out.contains("\"status\":\"ok\"") {
                return out;
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("proxy on port {} did not become healthy", port);
}

fn proxy_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_token-saver"))
}

fn start_proxy(args: &[&str], home: &PathBuf) -> (ChildGuard, u16) {
    let mut child = proxy_cmd()
        .args(args)
        .env("HOME", home)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().expect("piped stderr");
    let mut reader = BufReader::new(stderr);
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
    (
        ChildGuard {
            child,
            _stderr: Some(reader),
        },
        port,
    )
}

fn entries(home: &Path) -> Vec<serde_json::Value> {
    let log_path = home.join(".cache/token-saver/proxy.jsonl");
    let log = std::fs::read_to_string(&log_path).expect("JSONL log written");
    log.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn responses_body(call_id: &str, cmd: &str, output: &str) -> String {
    serde_json::json!({
        "model": "gpt-5.4",
        "input": [
            {"type": "function_call", "call_id": call_id, "name": "exec_command",
             "arguments": serde_json::json!({"cmd": cmd}).to_string()},
            {"type": "function_call_output", "call_id": call_id, "output": output}
        ]
    })
    .to_string()
}

fn git_status_output() -> &'static str {
    "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add\" to stage)\n\tmodified:   foo.go\n"
}

#[test]
fn cli_level_overrides_config_and_is_logged() {
    let dir = temp_dir("cli-level");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let upstream = TestUpstream::start();
    let config = write_config(&dir, 3, &upstream.url());
    let (guard, port) = start_proxy(&["--config", &config, "--level", "2", "--port", "0"], &home);
    let _guard = guard;
    let health = wait_for_health(port);
    assert!(health.contains("\"level\":2"), "{}", health);

    let status = git_status_output();
    let resp = http_request(
        port,
        "POST",
        "/v1/responses",
        &responses_body("c1", "git status", status),
    );
    assert!(resp.starts_with("HTTP/1.1 200"), "{}", resp);

    let forwarded = upstream.forwarded_output(0);
    assert!(forwarded.contains("On branch main"), "{}", forwarded);
    assert!(forwarded.contains("modified:   foo.go"), "{}", forwarded);
    assert!(
        !forwarded.contains("Your branch is up to date"),
        "{}",
        forwarded
    );
    assert!(!forwarded.contains("(use \"git add\""), "{}", forwarded);
    assert!(forwarded.len() < status.len(), "{}", forwarded);

    let entry = entries(&home).pop().expect("JSONL entry");
    assert_eq!(entry["level"], 2);
    assert_eq!(entry["tool_results"][0]["compactor"], "git_status");
    assert_eq!(entry["tool_results"][0]["original_chars"], status.len());
    assert!(
        entry["tool_results"][0]["compacted_chars"]
            .as_u64()
            .unwrap()
            < status.len() as u64,
        "{}",
        entry
    );
    assert!(
        entry["total_compacted_chars"].as_u64().unwrap()
            < entry["total_original_chars"].as_u64().unwrap(),
        "{}",
        entry
    );
}

#[test]
fn cli_level_zero_overrides_config_to_passthrough() {
    let dir = temp_dir("cli-level-zero");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let upstream = TestUpstream::start();
    let config = write_config(&dir, 3, &upstream.url());
    let (guard, port) = start_proxy(&["--config", &config, "--level", "0", "--port", "0"], &home);
    let _guard = guard;
    let health = wait_for_health(port);
    assert!(health.contains("\"level\":0"), "{}", health);

    let status = git_status_output();
    let resp = http_request(
        port,
        "POST",
        "/v1/responses",
        &responses_body("c0", "git status", status),
    );
    assert!(resp.starts_with("HTTP/1.1 200"), "{}", resp);

    let unknown = "\x1b[31mprogress 50%\x1b[0m\nprogress 50%\nSTATUS ok\nSTATUS ok\n";
    let resp = http_request(
        port,
        "POST",
        "/v1/responses",
        &responses_body("c1", "echo unknown", unknown),
    );
    assert!(resp.starts_with("HTTP/1.1 200"), "{}", resp);

    assert_eq!(upstream.forwarded_output(0), status);
    assert_eq!(upstream.forwarded_output(1), unknown);

    let entries = entries(&home);
    assert_eq!(
        entries.len(),
        2,
        "{}",
        serde_json::to_string(&entries).unwrap()
    );
    for entry in &entries {
        assert_eq!(entry["level"], 0, "{}", entry);
        assert_eq!(
            entry["tool_results"].as_array().unwrap().len(),
            1,
            "{}",
            entry
        );
        let tr = &entry["tool_results"][0];
        assert_eq!(tr["compactor"], "passthrough", "{}", tr);
        assert_eq!(tr["original_chars"], tr["compacted_chars"], "{}", tr);
        assert_eq!(
            entry["total_original_chars"], entry["total_compacted_chars"],
            "{}",
            entry
        );
    }
}

#[test]
fn config_level_applies_without_cli_flag() {
    let dir = temp_dir("config-level");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let upstream = TestUpstream::start();
    let config = write_config(&dir, 3, &upstream.url());
    let (guard, port) = start_proxy(&["--config", &config, "--port", "0"], &home);
    let _guard = guard;
    let health = wait_for_health(port);
    assert!(health.contains("\"level\":3"), "{}", health);

    let mut oneline = String::new();
    for i in 0..50 {
        oneline.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    let resp = http_request(
        port,
        "POST",
        "/v1/responses",
        &responses_body("c3", "git log --oneline", &oneline),
    );
    assert!(resp.starts_with("HTTP/1.1 200"), "{}", resp);

    let mut expected = String::new();
    for i in 0..10 {
        expected.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    expected.push_str("... +40 more commits\n");
    let forwarded = upstream.forwarded_output(0);
    let hint_prefix = format!("{}\n[token-saver recall: tks recall ", expected);
    assert!(
        forwarded.starts_with(&hint_prefix),
        "expected compacted output with recall hint: {}",
        forwarded
    );
    let id = forwarded
        .strip_prefix(&hint_prefix)
        .and_then(|rest| rest.strip_suffix(']'))
        .expect("recall hint suffix");
    assert_eq!(id.len(), 16);
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));

    let recalled = proxy_cmd()
        .args(["recall", id])
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(recalled.status.success());
    assert_eq!(String::from_utf8(recalled.stdout).unwrap(), oneline);

    let entry = entries(&home).pop().expect("JSONL entry");
    assert_eq!(entry["level"], 3);
    assert_eq!(entry["tool_results"][0]["compactor"], "git_log");
    assert_eq!(entry["tool_results"][0]["original_chars"], oneline.len());
    // Level 3 keeps 10 commits plus the omission line and recall hint.
    assert_eq!(
        entry["tool_results"][0]["compacted_chars"],
        forwarded.len(),
        "{}",
        entry
    );
}

#[test]
fn invalid_level_fails_startup() {
    let home = temp_home("invalid-level");
    let out = proxy_cmd()
        .args(["--level", "5", "--port", "0"])
        .env("HOME", home.as_os_str())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("compression level must be 0..=4"),
        "{}",
        stderr
    );

    let dir = temp_dir("invalid-config-level");
    let config = write_config(&dir, -1, "http://127.0.0.1:9");
    let out = proxy_cmd()
        .args(["--config", &config, "--port", "0"])
        .env("HOME", home.as_os_str())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("compression level must be 0..=4"),
        "{}",
        stderr
    );
}

#[test]
fn health_check_does_not_create_or_modify_log() {
    let dir = temp_dir("health-log");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let upstream = TestUpstream::start();
    let config = write_config(&dir, 3, &upstream.url());
    let (guard, port) = start_proxy(&["--config", &config, "--port", "0"], &home);
    let _guard = guard;
    wait_for_health(port);

    let log = home.join(".cache/token-saver/proxy.jsonl");
    let before = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(before.is_empty(), "unexpected initial log: {}", before);

    let health = http_request(port, "GET", "/health", "");
    assert!(health.starts_with("HTTP/1.1 200"), "{}", health);
    assert_eq!(std::fs::read_to_string(&log).unwrap_or_default(), before);

    std::fs::write(&log, "sentinel\n").unwrap();
    let health = http_request(port, "GET", "/health", "");
    assert!(health.starts_with("HTTP/1.1 200"), "{}", health);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "sentinel\n");
}

#[test]
fn forwarded_request_without_tool_results_does_not_log() {
    let dir = temp_dir("no-tool-log");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let log = home.join(".cache/token-saver/proxy.jsonl");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "sentinel\n").unwrap();
    let upstream = TestUpstream::start();
    let config = write_config(&dir, 3, &upstream.url());
    let (guard, port) = start_proxy(&["--config", &config, "--port", "0"], &home);
    let _guard = guard;
    wait_for_health(port);

    let before = std::fs::read_to_string(&log).unwrap();
    assert_eq!(before, "sentinel\n");
    let body = serde_json::json!({
        "model": "gpt-5.4",
        "input": [{"type": "message", "role": "user", "content": "hello"}]
    })
    .to_string();
    let resp = http_request(port, "POST", "/v1/responses", &body);
    assert!(resp.starts_with("HTTP/1.1 200"), "{}", resp);

    assert_eq!(std::fs::read_to_string(&log).unwrap(), before);
}

#[test]
fn upstream_failure_with_tool_results_does_not_log() {
    let dir = temp_dir("upstream-fail-log");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let log = home.join(".cache/token-saver/proxy.jsonl");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "sentinel\n").unwrap();
    let dead_port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let config = write_config(&dir, 3, &format!("http://127.0.0.1:{}", dead_port));
    let (guard, port) = start_proxy(&["--config", &config, "--port", "0"], &home);
    let _guard = guard;
    wait_for_health(port);

    let before = std::fs::read_to_string(&log).unwrap();
    assert_eq!(before, "sentinel\n");
    let status = git_status_output();
    let resp = http_request(
        port,
        "POST",
        "/v1/responses",
        &responses_body("c1", "git status", status),
    );
    assert!(resp.starts_with("HTTP/1.1 502"), "{}", resp);

    assert_eq!(std::fs::read_to_string(&log).unwrap(), before);
}

#[test]
fn logged_entry_includes_request_cwd_and_omits_when_absent() {
    let dir = temp_dir("request-cwd-log");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let upstream = TestUpstream::start();
    let config = write_config(&dir, 3, &upstream.url());
    let (guard, port) = start_proxy(&["--config", &config, "--port", "0"], &home);
    let _guard = guard;
    wait_for_health(port);

    let status = git_status_output();
    let body = serde_json::json!({
        "model": "gpt-5.4",
        "cwd": " /work/proj ",
        "input": [
            {"type": "function_call", "call_id": "c1", "name": "exec_command",
             "arguments": serde_json::json!({"cmd": "git status"}).to_string()},
            {"type": "function_call_output", "call_id": "c1", "output": status}
        ]
    })
    .to_string();
    let resp = http_request(port, "POST", "/v1/responses", &body);
    assert!(resp.starts_with("HTTP/1.1 200"), "{}", resp);

    let logged = entries(&home);
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0]["cwd"], "/work/proj");

    let resp = http_request(
        port,
        "POST",
        "/v1/responses",
        &responses_body("c2", "git status", status),
    );
    assert!(resp.starts_with("HTTP/1.1 200"), "{}", resp);

    let logged = entries(&home);
    assert_eq!(logged.len(), 2);
    assert!(logged[1].get("cwd").is_none(), "{}", logged[1]);

    let blank_cwd = serde_json::json!({
        "model": "gpt-5.4",
        "cwd": "   ",
        "input": [
            {"type": "function_call", "call_id": "c3", "name": "exec_command",
             "arguments": serde_json::json!({"cmd": "git status"}).to_string()},
            {"type": "function_call_output", "call_id": "c3", "output": status}
        ]
    })
    .to_string();
    let resp = http_request(port, "POST", "/v1/responses", &blank_cwd);
    assert!(resp.starts_with("HTTP/1.1 200"), "{}", resp);

    let logged = entries(&home);
    assert_eq!(logged.len(), 3);
    assert!(logged[2].get("cwd").is_none(), "{}", logged[2]);
}
