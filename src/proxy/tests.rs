use super::proxy::*;
use super::{
    is_codex_subscription_upstream, split_codex_envelope, turn_index, BashReadRange,
    CodexAuthSource,
};
use axum::body::Body;
use axum::extract::Request as AxumRequest;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Router;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::compact::Registry;
use crate::telemetry::Logger;

fn new_test_proxy(upstream: &str) -> Proxy {
    let mut p = Proxy::new(Config {
        upstream: upstream.to_string(),
        verbose: false,
        logger: Arc::new(Logger::in_memory()),
        registry: Arc::new(Registry::default_registry()),
        dump_dir: String::new(),
    });
    p.codex_auth = None;
    p
}

fn headers_with(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.insert(
            HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    h
}

fn temp_dir() -> std::path::PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("token-saver-test-{}-{}", std::process::id(), n));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn split_codex_envelope_cases() {
    let raw = "Chunk ID: abc123\nWall time: 0.05 seconds\nProcess exited with code 0\nOriginal token count: 80\nOutput:\nOn branch main\n";
    let (header, body, ok) = split_codex_envelope(raw);
    assert!(ok);
    assert_eq!(body, "On branch main\n");
    assert_eq!(format!("{}{}", header, body), raw);

    let raw = "On branch main\nmodified: foo.go\n";
    let (header, body, ok) = split_codex_envelope(raw);
    assert!(!ok);
    assert_eq!(header, "");
    assert_eq!(body, raw);

    let raw = "Chunk ID: def456\nWall time: 0.10 seconds\nProcess exited with code 0\nOriginal token count: 14810\nOutput:\nTotal output lines: 1993\n\ndiff --git a/foo b/foo\n";
    let (header, body, ok) = split_codex_envelope(raw);
    assert!(ok);
    assert_eq!(body, "diff --git a/foo b/foo\n");
    assert!(header.contains("Total output lines: 1993"));
    assert_eq!(format!("{}{}", header, body), raw);

    let raw = "Chunk ID: 0\nWall time: 0.05 seconds\nProcess exited with code 0\nOriginal token count: 0\nOutput:\n";
    let (header, body, ok) = split_codex_envelope(raw);
    assert!(ok);
    assert_eq!(body, "");
    assert_eq!(header, raw);

    let raw = "Some other format\nOutput:\nhello\n";
    let (_, body, ok) = split_codex_envelope(raw);
    assert!(!ok);
    assert_eq!(body, raw);
}

#[test]
fn turn_index_cases() {
    let req = json!({"messages": [
        {"role": "user", "content": "hi"},
        {"role": "assistant", "content": "hello"},
        {"role": "user", "content": "next"},
        {"role": "assistant", "content": "ok"},
        {"role": "user", "content": "more"}
    ]});
    assert_eq!(turn_index(&req), 2);

    let req = json!({"input": [
        {"type": "message", "role": "user"},
        {"type": "function_call", "call_id": "c1"},
        {"type": "function_call_output", "call_id": "c1"},
        {"type": "function_call", "call_id": "c2"}
    ]});
    assert_eq!(turn_index(&req), 2);
    assert_eq!(turn_index(&json!({})), 0);
    assert_eq!(turn_index(&json!({"system": "anything"})), 0);
}

#[test]
fn bash_read_range_cases() {
    struct Case {
        name: &'static str,
        cmd: &'static str,
        ok: bool,
        path: &'static str,
        from: i64,
        to: i64,
    }
    let cases = [
        Case {
            name: "cat",
            cmd: "cat /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "less",
            cmd: "less /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "more",
            cmd: "more /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "nl bare",
            cmd: "nl /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "nl flag",
            cmd: "nl -ba /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "sed",
            cmd: "sed -n '10,30p' /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 10,
            to: 30,
        },
        Case {
            name: "head",
            cmd: "head -n 50 /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 1,
            to: 50,
        },
        Case {
            name: "tail",
            cmd: "tail -n 50 /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: -50,
            to: -1,
        },
        Case {
            name: "nl|sed",
            cmd: "nl -ba /a/b/c.go | sed -n '10,30p'",
            ok: true,
            path: "/a/b/c.go",
            from: 10,
            to: 30,
        },
        Case {
            name: "cd cat",
            cmd: "cd /tmp && cat /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "cd sed",
            cmd: "cd /tmp && sed -n '1,5p' /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 1,
            to: 5,
        },
        Case {
            name: "env",
            cmd: "LC_ALL=C cat /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "env cd",
            cmd: "LC_ALL=C cd /tmp && cat /a/b/c.go",
            ok: true,
            path: "/a/b/c.go",
            from: 0,
            to: 0,
        },
        Case {
            name: "grep",
            cmd: "grep -r foo /a",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "find",
            cmd: "find /a -name foo",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "ls",
            cmd: "ls /a",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "wc",
            cmd: "wc -l /a/b/c.go",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "dev",
            cmd: "cat /dev/null",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
        Case {
            name: "flag path",
            cmd: "cat -n",
            ok: false,
            path: "",
            from: 0,
            to: 0,
        },
    ];
    for c in cases {
        let got = BashReadRange::default();
        let res = super::parse_bash_read_range(c.cmd);
        match (res, c.ok) {
            (Some(r), true) => {
                assert_eq!(r.path, c.path, "{}", c.name);
                assert_eq!(r.range_from, c.from, "{}", c.name);
                assert_eq!(r.range_to, c.to, "{}", c.name);
            }
            (None, false) => {}
            (r, _) => panic!(
                "{}: unexpected result {:?} want ok={}",
                c.name,
                r.unwrap_or(got),
                c.ok
            ),
        }
    }
}

fn tool_use(name: &str, input: Value) -> ToolUse {
    ToolUse {
        name: name.to_string(),
        input: input.as_object().unwrap().clone(),
    }
}

#[test]
fn tool_read_target_cases() {
    let (path, rng) = tool_read_target(&tool_use("Read", json!({"file_path": "/a/b/c.go"})));
    assert_eq!(path, "/a/b/c.go");
    assert!(rng.is_none());

    let (path, rng) = tool_read_target(&tool_use(
        "Edit",
        json!({"file_path": "/x.go", "old_string": "a", "new_string": "b"}),
    ));
    assert_eq!(path, "/x.go");
    assert!(rng.is_none());

    let (path, rng) = tool_read_target(&tool_use("Bash", json!({"command": "cat foo/bar.txt"})));
    assert_eq!(path, "");
    assert!(rng.is_none());

    let (path, rng) = tool_read_target(&tool_use(
        "Bash",
        json!({"command": "cd /repo && sed -n '5,9p' /repo/main.go"}),
    ));
    assert_eq!(path, "/repo/main.go");
    let r = rng.unwrap();
    assert_eq!((r.from, r.to), (5, 9));

    let (path, rng) = tool_read_target(&tool_use("Bash", json!({"command": "cat /repo/main.go"})));
    assert_eq!(path, "/repo/main.go");
    assert!(rng.is_none());

    let (path, rng) = tool_read_target(&tool_use(
        "Read",
        json!({"file_path": "/a/b/App.tsx", "offset": 100, "limit": 50}),
    ));
    assert_eq!(path, "/a/b/App.tsx");
    let r = rng.unwrap();
    assert_eq!((r.from, r.to), (100, 149));

    let (_, rng) = tool_read_target(&tool_use(
        "Read",
        json!({"file_path": "/a/b/App.tsx", "offset": 200}),
    ));
    let r = rng.unwrap();
    assert_eq!((r.from, r.to), (200, 0));

    let (_, rng) = tool_read_target(&tool_use(
        "Read",
        json!({"file_path": "/a/b/App.tsx", "limit": 50}),
    ));
    let r = rng.unwrap();
    assert_eq!((r.from, r.to), (1, 50));

    let (path, rng) = tool_read_target(&tool_use(
        "Read",
        json!({"file_path": "/a/b/App.tsx", "offset": "garbage"}),
    ));
    assert_eq!(path, "/a/b/App.tsx");
    assert!(rng.is_none());
}

#[test]
fn codex_auth_source_tests() {
    let dir = temp_dir();
    let path = dir.join("auth.json");
    std::fs::write(&path, r#"{"tokens": {"id_token": "eyJ...", "access_token": "at-abc", "refresh_token": "rt-xyz", "account_id": "acc-42"}}"#).unwrap();
    let src = CodexAuthSource::with_path(path.clone());
    let got = src.load().expect("subscription auth");
    assert_eq!(got.access_token, "at-abc");
    assert_eq!(got.account_id, "acc-42");
    let got2 = src.load().unwrap();
    assert!(Arc::ptr_eq(&got, &got2), "expected cached pointer reuse");

    let dir = temp_dir();
    let path = dir.join("auth.json");
    std::fs::write(
        &path,
        r#"{"OPENAI_API_KEY":"sk-abc","auth_mode":"api_key"}"#,
    )
    .unwrap();
    let src = CodexAuthSource::with_path(path);
    assert!(src.load().is_none());

    let src = CodexAuthSource::with_path(temp_dir().join("does-not-exist.json"));
    assert!(src.load().is_none());

    let dir = temp_dir();
    let path = dir.join("auth.json");
    std::fs::write(
        &path,
        r#"{"tokens":{"access_token":"old","account_id":"acc"}}"#,
    )
    .unwrap();
    let src = CodexAuthSource::with_path(path.clone());
    assert_eq!(src.load().unwrap().access_token, "old");
    std::fs::write(
        &path,
        r#"{"tokens":{"access_token":"new","account_id":"acc"}}"#,
    )
    .unwrap();
    let f = std::fs::File::options().write(true).open(&path).unwrap();
    let future = SystemTime::now() + Duration::from_secs(2);
    f.set_times(std::fs::FileTimes::new().set_modified(future))
        .unwrap();
    drop(f);
    assert_eq!(src.load().unwrap().access_token, "new");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn codex_subscription_upstream_cases() {
    let cases = [
        ("https://codex.openai.com", true),
        ("https://codex.openai.com/", true),
        ("https://codex.openai.com/v1", true),
        ("https://CODEX.OPENAI.COM", true),
        ("https://api.openai.com", false),
        ("https://api.openai.com/v1", false),
        ("https://api.anthropic.com", false),
        ("http://localhost:8081", false),
        ("https://codex.openai.com.evil.tld", false),
        ("", false),
    ];
    for (input, want) in cases {
        assert_eq!(
            is_codex_subscription_upstream(input),
            want,
            "input {}",
            input
        );
    }
}

#[test]
fn resolve_upstream_tests() {
    let p = new_test_proxy("https://custom.api.example.com");
    assert_eq!(
        p.resolve_upstream("/", &HeaderMap::new()),
        "https://custom.api.example.com"
    );

    let p = new_test_proxy("");
    assert_eq!(
        p.resolve_upstream("/", &headers_with(&[("x-api-key", "sk-ant-xxx")])),
        ANTHROPIC_API
    );
    assert_eq!(
        p.resolve_upstream(
            "/",
            &headers_with(&[("Authorization", "Bearer sk-openai-xxx")])
        ),
        OPENAI_API
    );
    assert_eq!(p.resolve_upstream("/", &HeaderMap::new()), "");

    let p = new_test_proxy("https://example.com/");
    assert!(!p.resolve_upstream("/", &HeaderMap::new()).ends_with('/'));

    let dir = temp_dir();
    let auth_path = dir.join("auth.json");
    std::fs::write(&auth_path, r#"{"tokens":{"access_token":"tok"}}"#).unwrap();
    let mut p = new_test_proxy("");
    p.codex_auth = Some(CodexAuthSource::with_path(auth_path.clone()));
    assert_eq!(
        p.resolve_upstream("/v1/responses", &HeaderMap::new()),
        CODEX_API
    );
    assert_eq!(
        p.resolve_upstream(
            "/v1/responses",
            &headers_with(&[("Authorization", "Bearer sk-openai-xxx")])
        ),
        OPENAI_API
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_tool_use_map_and_content_tests() {
    let messages = json!([
        {"role": "assistant", "content": [
            {"type": "tool_use", "id": "tu_001", "name": "Bash", "input": {"command": "git status"}}
        ]}
    ]);
    let m = build_tool_use_map(messages.as_array().unwrap());
    let tu = m.get("tu_001").unwrap();
    assert_eq!(tu.name, "Bash");

    let messages = json!([
        {"role": "user", "content": [
            {"type": "tool_use", "id": "tu_bad", "name": "Bash", "input": {}}
        ]}
    ]);
    let m = build_tool_use_map(messages.as_array().unwrap());
    assert!(!m.contains_key("tu_bad"));
    assert!(build_tool_use_map(&[]).is_empty());

    let block = json!({"content": "hello world"})
        .as_object()
        .unwrap()
        .clone();
    assert_eq!(extract_text_content(&block), "hello world");

    let block = json!({"content": [
        {"type": "text", "text": "first"},
        {"type": "text", "text": "second"}
    ]})
    .as_object()
    .unwrap()
    .clone();
    let got = extract_text_content(&block);
    assert!(got.contains("first") && got.contains("second"));

    let block = json!({"content": 42}).as_object().unwrap().clone();
    assert_eq!(extract_text_content(&block), "");

    let mut block = json!({"type": "tool_result", "content": "original"})
        .as_object()
        .unwrap()
        .clone();
    set_text_content(&mut block, "compacted");
    assert_eq!(block["content"], "compacted");

    let mut block =
        json!({"type": "tool_result", "content": [{"type": "text", "text": "original"}]})
            .as_object()
            .unwrap()
            .clone();
    set_text_content(&mut block, "compacted");
    let arr = block["content"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["text"], "compacted");

    let mut block = json!({"type": "tool_result", "content": [
        {"type": "text", "text": "block one"},
        {"type": "text", "text": "block two"},
        {"type": "text", "text": "block three"}
    ]})
    .as_object()
    .unwrap()
    .clone();
    set_text_content(&mut block, "compacted");
    let arr = block["content"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["text"], "compacted");
}

fn build_request_body(
    tool_use_id: &str,
    tool_name: &str,
    input: Value,
    raw_output: &str,
) -> Vec<u8> {
    let body = json!({
        "model": "claude-opus-4-5",
        "messages": [
            {"role": "assistant", "content": [
                {"type": "tool_use", "id": tool_use_id, "name": tool_name, "input": input}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": tool_use_id, "content": raw_output}
            ]}
        ]
    });
    serde_json::to_vec(&body).unwrap()
}

fn build_responses_request_body(
    call_id: &str,
    tool_type: &str,
    tool_name: &str,
    raw_input: &str,
    raw_output: &str,
) -> Vec<u8> {
    let mut call = json!({"type": tool_type, "call_id": call_id, "name": tool_name});
    if tool_type == "function_call" {
        call["arguments"] = json!(raw_input);
    } else {
        call["input"] = json!(raw_input);
    }
    let out_type = tool_type.replacen("call", "call_output", 1);
    let body = json!({
        "model": "gpt-5.4",
        "input": [
            call,
            {"type": out_type, "call_id": call_id, "output": raw_output}
        ]
    });
    serde_json::to_vec(&body).unwrap()
}

#[test]
fn process_request_anthropic_cases() {
    let p = new_test_proxy("https://example.com");
    let raw_status = "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n\tmodified:   bar.go\n\nno changes added to commit\n";
    let body = build_request_body("tu_1", "Bash", json!({"command": "git status"}), raw_status);
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/messages", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results.len(), 1);
    let tr = &entry.tool_results[0];
    assert_eq!(tr.compactor, "git_status");
    assert!(tr.compacted_chars < tr.original_chars);

    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let compacted = out["messages"][1]["content"][0]["content"]
        .as_str()
        .unwrap();
    assert!(!compacted.contains("(use \"git add\""));

    let body = json!({"messages": [
        {"role": "assistant", "content": [{"type": "tool_use", "id": "tu_err", "name": "Bash", "input": {"command": "git status"}}]},
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu_err", "is_error": true, "content": "permission denied"}]}
    ]});
    let raw = serde_json::to_vec(&body).unwrap();
    let (_, entry) = p.process_request(&raw, "POST", "/v1/messages", "application/json");
    assert!(entry.map(|e| e.tool_results.is_empty()).unwrap_or(true));

    let body = b"{\"messages\":[]}";
    let (out, entry) = p.process_request(body, "GET", "/v1/messages", "application/json");
    assert!(entry.is_none());
    assert_eq!(out, body);

    let body = b"{\"model\":\"claude-opus-4-5\"}";
    let (out, entry) = p.process_request(body, "POST", "/v1/messages", "application/json");
    assert!(entry.is_none());
    assert_eq!(out, body);

    let body = json!({"messages": [
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu_orphan", "content": "some output"}]}
    ]});
    let raw = serde_json::to_vec(&body).unwrap();
    let (_, entry) = p.process_request(&raw, "POST", "/v1/messages", "application/json");
    assert!(entry.map(|e| e.tool_results.is_empty()).unwrap_or(true));
}

#[test]
fn process_request_responses_cases() {
    let p = new_test_proxy("https://example.com");
    let raw_status = "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n";
    let body = build_responses_request_body(
        "call_1",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        raw_status,
    );
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results.len(), 1);
    assert_eq!(entry.tool_results[0].tool_name, "Bash");
    assert_eq!(entry.tool_results[0].compactor, "git_status");

    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let compacted = out["input"][1]["output"].as_str().unwrap();
    assert!(!compacted.contains("(use \"git add\""));

    let raw_status = "Chunk ID: abc123\nWall time: 0.05 seconds\nProcess exited with code 0\nOriginal token count: 80\nOutput:\nOn branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n";
    let body = build_responses_request_body(
        "call_env",
        "function_call",
        "exec_command",
        r#"{"cmd":"git status"}"#,
        raw_status,
    );
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "git_status");
    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let compacted = out["input"][1]["output"].as_str().unwrap();
    assert!(compacted.starts_with("Chunk ID: abc123"), "{}", compacted);
    assert!(compacted.contains("Output:\n"));
    assert!(!compacted.contains("(use \"git add\""));
    assert!(compacted.len() < raw_status.len());

    let mut b = String::from("total 48\n");
    for i in 0..30 {
        b.push_str(&format!(
            "-rw-r--r--  1 u  g  {:4} Apr  1 10:00 file{:02}.txt\n",
            100 * (i + 1),
            i
        ));
    }
    let raw = b;
    let body = json!({
        "model": "gpt-5.4",
        "input": [
            {"type": "custom_tool_call", "call_id": "call_2", "name": "exec_command", "input": "ls -la"},
            {"type": "custom_tool_call_output", "call_id": "call_2", "output": [{"type": "input_text", "text": raw}]}
        ]
    });
    let body_bytes = serde_json::to_vec(&body).unwrap();
    let (new_body, entry) =
        p.process_request(&body_bytes, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results[0].compactor, "ls");
    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let got = out["input"][1]["output"][0]["text"].as_str().unwrap();
    assert!(!got.contains("total 48"), "{}", got);
    assert_ne!(got, raw);
}

fn build_anthropic_history_body(n: usize, last_is_tool_result: bool) -> Vec<u8> {
    let mut msgs: Vec<Value> = vec![json!({"role": "user", "content": "kick off"})];
    for i in 1..=n {
        let tool_id = format!("tu_{}", i);
        msgs.push(json!({"role": "assistant", "content": [
            {"type": "tool_use", "id": tool_id, "name": "Bash", "input": {"command": "git status"}}
        ]}));
        msgs.push(json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tool_id, "content": "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n"}
        ]}));
    }
    if !last_is_tool_result {
        msgs.push(json!({"role": "user", "content": "follow-up question with no tool"}));
    }
    serde_json::to_vec(&json!({"model": "claude-opus-4-5", "messages": msgs})).unwrap()
}

fn build_responses_history_body(n: usize) -> Vec<u8> {
    let mut input: Vec<Value> =
        vec![json!({"type": "message", "role": "user", "content": "kick off"})];
    for i in 1..=n {
        let call_id = format!("call_{}", i);
        input.push(json!({"type": "function_call", "call_id": call_id, "name": "exec_command", "arguments": r#"{"cmd":"git status"}"#}));
        input.push(json!({"type": "function_call_output", "call_id": call_id, "output": "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\n\tmodified:   foo.go\n"}));
    }
    serde_json::to_vec(&json!({"model": "gpt-5.4", "input": input})).unwrap()
}

#[test]
fn telemetry_only_trailing_turn() {
    let p = new_test_proxy("https://example.com");
    let body = build_anthropic_history_body(4, true);
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/messages", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results.len(), 1);
    assert_eq!(entry.tool_results[0].tool_use_id, "tu_4");
    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let mut compacted_count = 0;
    for msg in out["messages"].as_array().unwrap() {
        if msg["role"] != "user" {
            continue;
        }
        if let Some(content) = msg["content"].as_array() {
            for blk in content {
                if blk["type"] != "tool_result" {
                    continue;
                }
                let text = blk["content"].as_str().unwrap_or("");
                if text.is_empty() || text.contains("(use \"git add\"") {
                    continue;
                }
                compacted_count += 1;
            }
        }
    }
    assert_eq!(compacted_count, 4);

    let body = build_anthropic_history_body(2, false);
    let (_, entry) = p.process_request(&body, "POST", "/v1/messages", "application/json");
    assert!(entry.map(|e| e.tool_results.is_empty()).unwrap_or(true));

    let body = build_responses_history_body(5);
    let (new_body, entry) = p.process_request(&body, "POST", "/v1/responses", "application/json");
    let entry = entry.expect("entry");
    assert_eq!(entry.tool_results.len(), 1);
    assert_eq!(entry.tool_results[0].tool_use_id, "call_5");
    let out: Value = serde_json::from_slice(&new_body).unwrap();
    let mut compacted_count = 0;
    for it in out["input"].as_array().unwrap() {
        if it["type"] != "function_call_output" {
            continue;
        }
        let text = it["output"].as_str().unwrap_or("");
        if text.is_empty() || text.contains("(use \"git add\"") {
            continue;
        }
        compacted_count += 1;
    }
    assert_eq!(compacted_count, 5);
}

async fn echo(req: AxumRequest) -> Response {
    let bytes = axum::body::to_bytes(req.into_body(), usize::MAX)
        .await
        .unwrap();
    Response::builder()
        .header("content-type", "application/json")
        .body(Body::from(bytes))
        .unwrap()
}

#[tokio::test]
async fn handler_forwards_to_upstream() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().fallback(echo);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let p = new_test_proxy(&format!("http://{}", addr));
    let raw_status = "On branch main\n\tmodified: file.go\n(use \"git add\" to stage)\n".repeat(5);
    let req_body = build_request_body(
        "tu_h1",
        "Bash",
        json!({"command": "git status"}),
        &raw_status,
    );

    let req = AxumRequest::builder()
        .method("POST")
        .uri("/v1/messages")
        .header("content-type", "application/json")
        .header("x-api-key", "sk-ant-test")
        .body(Body::from(req_body))
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let forwarded: Value = serde_json::from_slice(&bytes).unwrap();
    let compacted = forwarded["messages"][1]["content"][0]["content"]
        .as_str()
        .unwrap();
    assert!(!compacted.contains("(use \"git add\""), "{}", compacted);
    assert!(compacted.len() < raw_status.len());
}

#[tokio::test]
async fn handler_no_upstream_and_upstream_error() {
    let p = new_test_proxy("");
    let req = AxumRequest::builder()
        .method("GET")
        .uri("/v1/models")
        .body(Body::empty())
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let p = new_test_proxy(&format!("http://{}", addr));
    let req_body = build_request_body("tu_x", "Bash", json!({"command": "ls"}), "file.txt\n");
    let req = AxumRequest::builder()
        .method("POST")
        .uri("/v1/messages")
        .header("content-type", "application/json")
        .body(Body::from(req_body))
        .unwrap();
    let resp = p.handle_request(req).await;
    assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
}
