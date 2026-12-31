use chrono::{Local, TimeZone};
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_token-saver"))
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

fn temp_home(name: &str) -> TempDir {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "token-saver-gain-{}-{}-{}",
        name,
        std::process::id(),
        unique
    ));
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    TempDir::new(home, root)
}

fn log_path(home: &Path) -> PathBuf {
    home.join(".cache/token-saver/proxy.jsonl")
}

fn write_log_lines(home: &Path, lines: &[String]) {
    let path = log_path(home);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
}

fn entry_json(ts: i64, cwd: &str, results: Vec<Value>) -> String {
    json!({
        "ts": ts,
        "path": "/v1/responses",
        "tool_results": results,
        "total_original_chars": 0,
        "total_compacted_chars": 0,
        "total_saving_pct": 0,
        "turn_index": 0,
        "level": 2,
        "cwd": cwd
    })
    .to_string()
}

fn result(
    id: &str,
    tool: &str,
    input: &str,
    original: usize,
    compacted: usize,
    compactor: &str,
) -> Value {
    json!({
        "tool_use_id": id,
        "tool_name": tool,
        "input_summary": input,
        "original_chars": original,
        "compacted_chars": compacted,
        "saving_pct": 0,
        "compactor": compactor
    })
}

fn result_with_reason(
    id: &str,
    tool: &str,
    input: &str,
    original: usize,
    compacted: usize,
    compactor: &str,
    reason: &str,
) -> Value {
    let mut value = result(id, tool, input, original, compacted, compactor);
    value["passthrough_reason"] = json!(reason);
    value
}

fn run_cmd(bin: &Path, home: &Path, args: &[&str], cwd: Option<&Path>) -> Output {
    // Copying a binary while other tests fork/spawn can briefly trigger
    // ExecutableFileBusy on Linux (a forked child inherits the write fd).
    const BUSY_RETRY_LIMIT: u32 = 20;
    let mut attempt = 0;
    loop {
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .env("HOME", home)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        match cmd.output() {
            Ok(out) => return out,
            Err(e)
                if e.kind() == std::io::ErrorKind::ExecutableFileBusy
                    && attempt < BUSY_RETRY_LIMIT =>
            {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => panic!("failed to run {:?}: {}", bin, e),
        }
    }
}

fn run_gain(home: &Path, args: &[&str]) -> Output {
    let mut all = vec!["gain"];
    all.extend_from_slice(args);
    run_cmd(&bin_path(), home, &all, None)
}

fn run_gain_in(home: &Path, args: &[&str], cwd: &Path) -> Output {
    let mut all = vec!["gain"];
    all.extend_from_slice(args);
    run_cmd(&bin_path(), home, &all, Some(cwd))
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_ok(out: &Output) {
    assert!(
        out.status.success(),
        "command failed: status={:?}\nstdout:\n{}\nstderr:\n{}",
        out.status.code(),
        stdout_of(out),
        stderr_of(out)
    );
}

fn pos(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("missing {:?} in:\n{}", needle, text))
}

#[test]
fn gain_default_summary_and_by_command_order() {
    let home = temp_home("summary");
    let now = Local::now().timestamp();
    let e1 = entry_json(
        now,
        "/work",
        vec![
            result("r1", "Bash", "git -C /repo status", 400, 100, "git_status"),
            result("r2", "Bash", "git status", 200, 100, "git_status"),
            result("r3", "Bash", "python -m pytest", 80, 20, "pytest"),
            result("r4", "Bash", "timeout 20 mvn test", 100, 50, "mvn"),
        ],
    );
    let e2 = entry_json(
        now + 1,
        "/work",
        vec![
            result("r5", "Bash", "pytest tests/test_a.py", 40, 20, "pytest"),
            result("r6", "Read", "ignored", 40, 20, "read"),
        ],
    );
    write_log_lines(&home, &[e1, e2]);

    let out = run_gain(&home, &[]);
    assert_ok(&out);
    let text = stdout_of(&out);
    assert!(
        text.contains("Token Saver Savings (Global Scope)"),
        "{}",
        text
    );
    assert!(text.contains("Total commands"), "{}", text);
    assert!(text.contains("215"), "{}", text);
    assert!(text.contains("Output tokens"), "{}", text);
    assert!(text.contains("78"), "{}", text);
    assert!(text.contains("137 (64.0%)"), "{}", text);
    assert!(text.contains("Avg per command"), "{}", text);
    assert!(text.contains("22 tokens saved"), "{}", text);
    assert!(text.contains("By Command"), "{}", text);
    assert!(text.contains("66.7%"), "{}", text);
    let p_git = pos(&text, "git status");
    let p_pytest = pos(&text, "pytest");
    let p_mvn = pos(&text, "mvn test");
    let p_read = pos(&text, "Read");
    assert!(
        p_git < p_pytest && p_pytest < p_mvn && p_mvn < p_read,
        "{}",
        text
    );
}

#[test]
fn gain_by_command_top_ten_and_truncation() {
    let home = temp_home("top10");
    let now = Local::now().timestamp();
    let long = "long_command_name_abcdefghijklmnopqrstuvwxyz";
    let mut results = vec![result("long", long, "", 5000, 0, "read")];
    for i in 0..11 {
        let name = format!("cmd{:02}", i);
        results.push(result(
            &format!("id{}", i),
            &name,
            "",
            (11 - i) * 100,
            0,
            "read",
        ));
    }
    write_log_lines(&home, &[entry_json(now, "/work", results)]);

    let out = run_gain(&home, &[]);
    assert_ok(&out);
    let text = stdout_of(&out);
    let cut = format!("{}…", long.chars().take(23).collect::<String>());
    assert!(text.contains(&cut), "{}", text);
    assert!(!text.contains(long), "{}", text);
    assert!(text.contains("cmd08"), "{}", text);
    assert!(!text.contains("cmd09"), "{}", text);
    assert!(!text.contains("cmd10"), "{}", text);

    let json_out = run_gain(&home, &["--format", "json"]);
    assert_ok(&json_out);
    let parsed: Value = serde_json::from_str(&stdout_of(&json_out)).unwrap();
    let rows = parsed["by_command"].as_array().unwrap();
    assert_eq!(rows.len(), 12);
    assert_eq!(rows[0]["name"], long);
    assert_eq!(rows[11]["name"], "cmd10");
}

#[test]
fn gain_history_and_period_views() {
    let home = temp_home("periods");
    let t1 = Local
        .with_ymd_and_hms(2026, 12, 28, 10, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    let t2 = Local
        .with_ymd_and_hms(2026, 12, 29, 11, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    let t3 = Local
        .with_ymd_and_hms(2027, 1, 5, 9, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    write_log_lines(
        &home,
        &[
            entry_json(
                t1,
                "/w",
                vec![result("r1", "Bash", "git status", 400, 100, "git_status")],
            ),
            entry_json(
                t2,
                "/w",
                vec![result("r2", "Bash", "cargo test", 200, 100, "cargo")],
            ),
            entry_json(
                t3,
                "/w",
                vec![result("r3", "Bash", "pytest", 80, 20, "pytest")],
            ),
        ],
    );

    let history = run_gain(&home, &["--history"]);
    assert_ok(&history);
    let text = stdout_of(&history);
    assert!(text.contains("Recent Commands"), "{}", text);
    assert!(text.contains("12-28 10:00"), "{}", text);
    assert!(
        text.contains("git status") && text.contains("cargo test") && text.contains("pytest"),
        "{}",
        text
    );

    let history_json = run_gain(&home, &["--history", "--format", "json"]);
    assert_ok(&history_json);
    let parsed: Value = serde_json::from_str(&stdout_of(&history_json)).unwrap();
    let rows = parsed["history"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["ts"], t1);
    assert_eq!(rows[0]["command"], "git status");
    assert_eq!(rows[1]["command"], "cargo test");
    assert_eq!(rows[2]["command"], "pytest");
    assert!(rows[0].get("saved_tokens").is_some());
    assert!(rows[0].get("saving_pct").is_some());

    let daily = stdout_of(&run_gain(&home, &["--daily"]));
    assert!(daily.contains("Daily Breakdown"), "{}", daily);
    assert!(
        daily.contains("2026-12-28") && daily.contains("2026-12-29"),
        "{}",
        daily
    );
    assert!(
        daily.contains("2027-01-05") && daily.contains("TOTAL"),
        "{}",
        daily
    );

    let weekly = stdout_of(&run_gain(&home, &["--weekly"]));
    assert!(weekly.contains("Weekly Breakdown"), "{}", weekly);
    assert!(
        weekly.contains("2026-12-28") && weekly.contains("2027-01-04"),
        "{}",
        weekly
    );

    let monthly = stdout_of(&run_gain(&home, &["--monthly"]));
    assert!(monthly.contains("Monthly Breakdown"), "{}", monthly);
    assert!(
        monthly.contains("2026-12") && monthly.contains("2027-01"),
        "{}",
        monthly
    );

    let all = stdout_of(&run_gain(&home, &["--all"]));
    assert!(
        pos(&all, "Daily Breakdown") < pos(&all, "Weekly Breakdown")
            && pos(&all, "Weekly Breakdown") < pos(&all, "Monthly Breakdown"),
        "{}",
        all
    );

    let period_json = run_gain(
        &home,
        &["--daily", "--weekly", "--monthly", "--format", "json"],
    );
    assert_ok(&period_json);
    let parsed: Value = serde_json::from_str(&stdout_of(&period_json)).unwrap();
    for key in ["daily", "weekly", "monthly"] {
        assert!(parsed[key].is_array(), "missing {} in {}", key, parsed);
    }
    let daily_periods: Vec<&str> = parsed["daily"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["period"].as_str().unwrap())
        .collect();
    assert!(daily_periods.contains(&"2026-12-28"));
    assert!(daily_periods.contains(&"2027-01-05"));
    let weekly_periods: Vec<&str> = parsed["weekly"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["period"].as_str().unwrap())
        .collect();
    assert!(weekly_periods.contains(&"2026-12-28"));
    assert!(weekly_periods.contains(&"2027-01-04"));
    let monthly_periods: Vec<&str> = parsed["monthly"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["period"].as_str().unwrap())
        .collect();
    assert!(monthly_periods.contains(&"2026-12") && monthly_periods.contains(&"2027-01"));

    let period_csv = stdout_of(&run_gain(&home, &["--daily", "--format", "csv"]));
    assert!(
        period_csv.starts_with(
            "kind,period,commands,input_tokens,output_tokens,saved_tokens,saving_pct\n"
        ),
        "{}",
        period_csv
    );
    assert!(period_csv.contains("daily,2026-12-28,"), "{}", period_csv);
    let all_csv = stdout_of(&run_gain(&home, &["--all", "--format", "csv"]));
    assert!(
        all_csv.contains("daily,") && all_csv.contains("weekly,") && all_csv.contains("monthly,"),
        "{}",
        all_csv
    );
}

#[test]
fn gain_json_and_csv_formats() {
    let home = temp_home("formats");
    let now = Local::now().timestamp();
    let special = "tool,\"x\"";
    let results = vec![
        result("r1", "Bash", "git status", 400, 100, "git_status"),
        result("r2", special, "", 4, 0, "read"),
    ];
    write_log_lines(&home, &[entry_json(now, "/w", results)]);

    let json_out = run_gain(&home, &["--format", "json"]);
    assert_ok(&json_out);
    let parsed: Value = serde_json::from_str(&stdout_of(&json_out)).unwrap();
    let summary = &parsed["summary"];
    assert_eq!(summary["total_commands"], 2);
    assert_eq!(summary["total_input"], 101);
    assert_eq!(summary["total_output"], 25);
    assert_eq!(summary["total_saved"], 76);
    assert_eq!(summary["total_original_chars"], 404);
    assert_eq!(summary["total_compacted_chars"], 100);
    let pct = summary["avg_savings_pct"].as_f64().unwrap();
    assert!((pct - 75.24752475).abs() < 0.001, "pct {}", pct);
    let rows = parsed["by_command"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| row["name"] == special));
    assert!(rows.iter().any(|row| row["name"] == "git status"));

    let csv_out = run_gain(&home, &["--format", "csv"]);
    assert_ok(&csv_out);
    let csv = stdout_of(&csv_out);
    assert!(
        csv.starts_with("command,count,saved_tokens,saving_pct\n"),
        "{}",
        csv
    );
    assert!(csv.contains("git status,1,75,75.0"), "{}", csv);
    let escaped = format!("\"{}\"", special.replace('"', "\"\""));
    assert!(csv.contains(&format!("{},1,1,100.0", escaped)), "{}", csv);
}

#[test]
fn gain_attribution_and_failures() {
    let home = temp_home("attribution");
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            "/w",
            vec![
                result("r1", "Bash", "git status", 400, 100, "git_status"),
                result("r2", "Bash", "pytest", 200, 100, "pytest"),
                result("r3", "Bash", "git diff", 100, 100, ""),
                result("r4", "Read", "ignored", 100, 100, "passthrough"),
            ],
        )],
    );

    let method = stdout_of(&run_gain(&home, &["--by-method"]));
    assert!(method.contains("By Method"), "{}", method);
    assert!(
        pos(&method, "git_status") < pos(&method, "pytest"),
        "{}",
        method
    );
    assert!(
        pos(&method, "pytest") < pos(&method, "passthrough"),
        "{}",
        method
    );
    assert!(method.contains("2 calls"), "{}", method);

    let rule = stdout_of(&run_gain(&home, &["--by-rule"]));
    assert!(rule.contains("By Rule"), "{}", rule);
    assert!(rule.contains("git_status"), "{}", rule);

    let layer = stdout_of(&run_gain(&home, &["--by-layer"]));
    assert!(layer.contains("By Layer"), "{}", layer);
    assert!(
        layer.contains("Bash") && layer.contains("Read"),
        "{}",
        layer
    );

    let combined = stdout_of(&run_gain(&home, &["--by-method", "--by-layer"]));
    assert!(
        pos(&combined, "By Method") < pos(&combined, "By Layer"),
        "{}",
        combined
    );

    let attr_json = run_gain(
        &home,
        &["--by-method", "--by-rule", "--by-layer", "--format", "json"],
    );
    assert_ok(&attr_json);
    let parsed: Value = serde_json::from_str(&stdout_of(&attr_json)).unwrap();
    assert!(parsed["by_method"].is_array());
    assert!(parsed["by_rule"].is_array());
    let layers = parsed["by_layer"].as_array().unwrap();
    let bash = layers.iter().find(|row| row["name"] == "Bash").unwrap();
    assert_eq!(bash["count"], 3);

    let failures = stdout_of(&run_gain(&home, &["--failures"]));
    assert!(
        failures.contains("Passthrough Tool Results"),
        "{}",
        failures
    );
    assert!(failures.contains("Total passthrough"), "{}", failures);
    assert!(
        failures.contains("git diff") && failures.contains("Read"),
        "{}",
        failures
    );
    assert!(
        failures.contains("Recent Passthrough (last 10)"),
        "{}",
        failures
    );

    let failures_json = run_gain(&home, &["--failures", "--format", "json"]);
    assert_ok(&failures_json);
    let parsed: Value = serde_json::from_str(&stdout_of(&failures_json)).unwrap();
    assert_eq!(parsed["total"], 2);
    let rows = parsed["by_command"].as_array().unwrap();
    assert!(rows.iter().any(|row| row["name"] == "git diff"));
    assert!(rows.iter().any(|row| row["name"] == "Read"));

    let precedence = stdout_of(&run_gain(&home, &["--failures", "--by-method"]));
    assert!(
        precedence.contains("Passthrough Tool Results"),
        "{}",
        precedence
    );
    assert!(!precedence.contains("By Method"), "{}", precedence);

    let no_failures = temp_home("no-failures");
    write_log_lines(
        &no_failures,
        &[entry_json(
            now,
            "/w",
            vec![result("r1", "Bash", "git status", 400, 100, "git_status")],
        )],
    );
    let empty_failures = stdout_of(&run_gain(&no_failures, &["--failures"]));
    assert!(
        empty_failures.contains("No passthrough tool results recorded."),
        "{}",
        empty_failures
    );
    let empty_failures_json = run_gain(&no_failures, &["--failures", "--format", "json"]);
    let parsed: Value = serde_json::from_str(&stdout_of(&empty_failures_json)).unwrap();
    assert_eq!(parsed["total"], 0);
    assert_eq!(parsed["by_command"].as_array().unwrap().len(), 0);
    assert_eq!(parsed["error_fallback_total"], 0);
    assert_eq!(
        parsed["error_fallback_by_compactor"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn gain_failures_reports_error_fallbacks() {
    let home = temp_home("error-fallbacks");
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            "/w",
            vec![
                result("r1", "Bash", "git status", 100, 100, "git_status/error"),
                result("r2", "Bash", "pytest", 100, 100, "recall_failed"),
                result("r3", "Bash", "pytest", 100, 100, "recall_failed"),
                result("r4", "Bash", "git diff", 100, 100, "passthrough"),
                result("r5", "Bash", "git log", 400, 100, "git_log"),
            ],
        )],
    );

    let out = run_gain(&home, &["--failures"]);
    assert_ok(&out);
    let text = stdout_of(&out);
    assert!(text.contains("Total passthrough"), "{}", text);
    assert!(text.contains("1x"), "{}", text);
    assert!(text.contains("Error Fallback Tool Results"), "{}", text);
    assert!(text.contains("Total error fallback"), "{}", text);
    assert!(text.contains("3"), "{}", text);
    assert!(
        text.contains("2x  recall_failed") && text.contains("1x  git_status/error"),
        "{}",
        text
    );
    assert!(
        text.contains("git status  [git_status/error]") && text.contains("pytest  [recall_failed]"),
        "{}",
        text
    );
    assert!(!text.contains("git log"), "{}", text);

    let out_json = run_gain(&home, &["--failures", "--format", "json"]);
    assert_ok(&out_json);
    let parsed: Value = serde_json::from_str(&stdout_of(&out_json)).unwrap();
    assert_eq!(parsed["total"], 1);
    assert_eq!(parsed["error_fallback_total"], 3);
    let rows = parsed["error_fallback_by_compactor"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["name"], "recall_failed");
    assert_eq!(rows[0]["count"], 2);
    assert_eq!(rows[1]["name"], "git_status/error");
    assert_eq!(rows[1]["count"], 1);
}

#[test]
fn gain_project_scope_filtering() {
    let home = temp_home("project");
    let root = home.parent().unwrap().to_path_buf();
    let scope = root.join("project");
    let nested = scope.join("sub");
    let sibling = root.join("project-other");
    let outside = root.join("other");
    for dir in [&scope, &nested, &sibling, &outside] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let scope_s = std::fs::canonicalize(&scope)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let nested_s = std::fs::canonicalize(&nested)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let sibling_s = std::fs::canonicalize(&sibling)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let outside_s = std::fs::canonicalize(&outside)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let now = Local::now().timestamp();
    let old = json!({
        "ts": now,
        "path": "/v1/responses",
        "tool_results": [result("old", "Bash", "oldcmd", 400, 100, "x")],
        "total_original_chars": 400,
        "total_compacted_chars": 100,
        "total_saving_pct": 75,
        "level": 2
    })
    .to_string();
    write_log_lines(
        &home,
        &[
            entry_json(
                now,
                &scope_s,
                vec![result("a", "Bash", "git status", 400, 100, "git_status")],
            ),
            entry_json(
                now + 1,
                &nested_s,
                vec![result("b", "Bash", "cargo test", 200, 100, "cargo")],
            ),
            entry_json(
                now + 2,
                &sibling_s,
                vec![result("c", "Bash", "pytest", 400, 100, "pytest")],
            ),
            entry_json(
                now + 3,
                &outside_s,
                vec![result("d", "Bash", "mvn test", 400, 100, "mvn")],
            ),
            entry_json(
                now + 4,
                "",
                vec![result("e", "Bash", "go build", 400, 100, "go")],
            ),
            old,
        ],
    );

    let text_out = run_gain_in(&home, &["--project"], &scope);
    assert_ok(&text_out);
    let text = stdout_of(&text_out);
    assert!(
        text.contains("Token Saver Savings (Project Scope)"),
        "{}",
        text
    );
    assert!(text.contains(&format!("Scope: {}", scope_s)), "{}", text);
    assert!(
        text.contains("git status") && text.contains("cargo test"),
        "{}",
        text
    );
    for absent in ["pytest", "mvn test", "go build", "oldcmd"] {
        assert!(!text.contains(absent), "unexpected {} in {}", absent, text);
    }

    let json_out = run_gain_in(&home, &["--project", "--format", "json"], &scope);
    assert_ok(&json_out);
    let parsed: Value = serde_json::from_str(&stdout_of(&json_out)).unwrap();
    assert_eq!(parsed["summary"]["total_commands"], 2);
    let names: Vec<&str> = parsed["by_command"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["git status", "cargo test"]);

    let empty_home = temp_home("project-empty");
    write_log_lines(
        &empty_home,
        &[entry_json(
            now,
            &outside_s,
            vec![result("x", "Bash", "git status", 400, 100, "git_status")],
        )],
    );
    let no_data = run_gain_in(&empty_home, &["--project", "--by-method"], &scope);
    assert_ok(&no_data);
    let text = stdout_of(&no_data);
    assert!(
        text.contains("By Method") && text.contains("(no data)"),
        "{}",
        text
    );
}

#[test]
fn gain_old_log_compatibility_empty_and_reset() {
    let home = temp_home("oldlog");
    let now = Local::now().timestamp();
    let old = r#"{"ts":1750000000,"path":"/v1/responses","tool_results":[{"tool_use_id":"a","tool_name":"Bash","input_summary":"git status","original_chars":400,"compacted_chars":100,"saving_pct":75,"compactor":"git_status"}],"total_original_chars":400,"total_compacted_chars":100,"total_saving_pct":75,"level":2}"#.to_string();
    write_log_lines(&home, &[old, String::new(), "{not json".to_string()]);
    let json_out = run_gain(&home, &["--format", "json"]);
    assert_ok(&json_out);
    let parsed: Value = serde_json::from_str(&stdout_of(&json_out)).unwrap();
    assert_eq!(parsed["summary"]["total_commands"], 1);
    assert_eq!(parsed["by_command"][0]["name"], "git status");

    let empty_home = temp_home("empty");
    let empty_text = run_gain(&empty_home, &[]);
    assert_ok(&empty_text);
    let text = stdout_of(&empty_text);
    assert!(text.contains("No tracking data yet."), "{}", text);
    assert!(text.contains("Run Codex through token-saver"), "{}", text);
    let empty_json = run_gain(&empty_home, &["--format", "json"]);
    let parsed: Value = serde_json::from_str(&stdout_of(&empty_json)).unwrap();
    assert_eq!(parsed["summary"]["total_commands"], 0);
    assert_eq!(parsed["by_command"].as_array().unwrap().len(), 0);
    let empty_csv = stdout_of(&run_gain(&empty_home, &["--format", "csv"]));
    assert_eq!(empty_csv.trim(), "command,count,saved_tokens,saving_pct");
    let empty_method = stdout_of(&run_gain(&empty_home, &["--by-method"]));
    assert!(
        empty_method.contains("By Method") && empty_method.contains("(no data)"),
        "{}",
        empty_method
    );

    let log = log_path(&home);
    let before = std::fs::read_to_string(&log).unwrap();
    let refused = run_gain(&home, &["--reset"]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(
        stderr_of(&refused).contains("--reset needs --yes"),
        "{}",
        stderr_of(&refused)
    );
    assert_eq!(std::fs::read_to_string(&log).unwrap(), before);

    let reset = run_gain(&home, &["--reset", "--yes"]);
    assert_ok(&reset);
    assert!(
        stdout_of(&reset).contains("Savings stats reset."),
        "{}",
        stdout_of(&reset)
    );
    assert!(log.exists());
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "");
    let mut file = OpenOptions::new().append(true).open(&log).unwrap();
    writeln!(
        file,
        "{}",
        entry_json(
            now,
            "/w",
            vec![result("n", "Bash", "git status", 400, 100, "git_status")]
        )
    )
    .unwrap();
    let after_reset = run_gain(&home, &["--format", "json"]);
    let parsed: Value = serde_json::from_str(&stdout_of(&after_reset)).unwrap();
    assert_eq!(parsed["summary"]["total_commands"], 1);

    let fresh_home = temp_home("reset-new");
    let created = run_gain(&fresh_home, &["--reset", "--yes"]);
    assert_ok(&created);
    let fresh_log = log_path(&fresh_home);
    assert!(fresh_log.exists());
    assert_eq!(std::fs::read_to_string(&fresh_log).unwrap(), "");
}

#[test]
fn gain_cli_errors_help_and_unsupported() {
    let home = temp_home("errors");
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            "/w",
            vec![result("r", "Bash", "git status", 400, 100, "git_status")],
        )],
    );
    let log = log_path(&home);
    let before = std::fs::read_to_string(&log).unwrap();

    for args in [
        vec!["--recalls"],
        vec!["--by-pipeline"],
        vec!["--pipeline", "foo"],
        vec!["--pipeline"],
        vec!["--shadow"],
    ] {
        let out = run_gain(&home, &args);
        assert_eq!(out.status.code(), Some(2), "args {:?}", args);
        let err = stderr_of(&out);
        assert!(err.starts_with("token-saver:"), "args {:?}: {}", args, err);
        assert!(err.contains("is not available"), "args {:?}: {}", args, err);
        assert!(
            err.contains("does not implement RTK"),
            "args {:?}: {}",
            args,
            err
        );
        assert!(stdout_of(&out).is_empty(), "args {:?}", args);
    }
    let pipeline = run_gain(&home, &["--pipeline"]);
    assert!(
        stderr_of(&pipeline).contains("--pipeline is not available"),
        "{}",
        stderr_of(&pipeline)
    );

    let guarded_reset = run_gain(&home, &["--reset", "--yes", "--recalls"]);
    assert_eq!(guarded_reset.status.code(), Some(2));
    assert!(stderr_of(&guarded_reset).contains("--recalls is not available"));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), before);

    let help = run_gain(&home, &["--help", "--recalls", "--reset", "--yes"]);
    assert_ok(&help);
    let help_err = stderr_of(&help);
    assert!(
        help_err.contains("Usage: token-saver gain [OPTIONS]"),
        "{}",
        help_err
    );
    assert!(help_err.contains("Options:"), "{}", help_err);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), before);

    let bogus = run_gain(&home, &["--bogus"]);
    assert_eq!(bogus.status.code(), Some(2));
    assert!(stderr_of(&bogus).contains("flag provided but not defined: -bogus"));
    assert!(stderr_of(&bogus).contains("Usage: token-saver gain [OPTIONS]"));

    let positional = run_gain(&home, &["foo"]);
    assert_eq!(positional.status.code(), Some(2));
    assert!(stderr_of(&positional).contains("unexpected argument"));
    assert!(stderr_of(&positional).contains("Usage: token-saver gain [OPTIONS]"));

    for (args, needle) in [
        (vec!["--format", "xml"], "invalid format"),
        (vec!["--tier", "ultra"], "invalid tier"),
        (vec!["--format"], "flag needs an argument"),
        (vec!["--tier"], "flag needs an argument"),
    ] {
        let out = run_gain(&home, &args);
        assert_eq!(out.status.code(), Some(2), "args {:?}", args);
        let err = stderr_of(&out);
        assert!(err.contains(needle), "args {:?}: {}", args, err);
        assert!(
            err.contains("Usage: token-saver gain [OPTIONS]"),
            "args {:?}: {}",
            args,
            err
        );
    }

    let inline = run_gain(&home, &["--format=json", "--tier=pro"]);
    assert_ok(&inline);
    serde_json::from_str::<Value>(&stdout_of(&inline)).unwrap();
}

#[test]
fn gain_graph_quota_watch_and_text() {
    let home = temp_home("graph");
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            "/w",
            vec![result("r", "Bash", "git status", 400, 100, "git_status")],
        )],
    );

    let graph = run_gain(&home, &["--graph"]);
    assert_ok(&graph);
    let text = stdout_of(&graph);
    assert!(text.contains("Daily Savings (last 30 days)"), "{}", text);
    assert!(text.contains("█"), "{}", text);

    let old_home = temp_home("graph-old");
    write_log_lines(
        &old_home,
        &[entry_json(
            now - 40 * 24 * 3600,
            "/w",
            vec![result("o", "Bash", "git status", 400, 100, "git_status")],
        )],
    );
    let old_graph = run_gain(&old_home, &["--graph"]);
    assert_ok(&old_graph);
    assert!(
        !stdout_of(&old_graph).contains("Daily Savings"),
        "{}",
        stdout_of(&old_graph)
    );

    let default_quota = stdout_of(&run_gain(&home, &["--quota"]));
    assert!(
        default_quota.contains("Monthly Quota Analysis"),
        "{}",
        default_quota
    );
    assert!(
        default_quota.contains("Max 20x ($200/mo)"),
        "{}",
        default_quota
    );
    assert!(
        default_quota.contains("Quota preserved"),
        "{}",
        default_quota
    );

    let pro = stdout_of(&run_gain(&home, &["-t", "pro", "--quota"]));
    assert!(pro.contains("Pro ($20/mo)"), "{}", pro);
    let five = stdout_of(&run_gain(&home, &["--quota", "--tier=5x"]));
    assert!(five.contains("Max 5x ($100/mo)"), "{}", five);

    let combined = stdout_of(&run_gain(&home, &["--quota", "--graph", "--history"]));
    assert!(
        combined.contains("Daily Savings (last 30 days)"),
        "{}",
        combined
    );
    assert!(combined.contains("Recent Commands"), "{}", combined);
    assert!(combined.contains("Monthly Quota Analysis"), "{}", combined);

    let watch = run_gain(&home, &["--watch"]);
    assert_ok(&watch);
    assert!(
        stderr_of(&watch).contains("--watch needs a terminal"),
        "{}",
        stderr_of(&watch)
    );
    assert!(
        stdout_of(&watch).contains("Token Saver Savings (Global Scope)"),
        "{}",
        stdout_of(&watch)
    );
    assert!(
        !stdout_of(&watch).contains("Refreshing every"),
        "{}",
        stdout_of(&watch)
    );

    let watch_text = run_gain(&home, &["--watch", "--text"]);
    assert_ok(&watch_text);
    assert!(
        !stderr_of(&watch_text).contains("--watch needs a terminal"),
        "{}",
        stderr_of(&watch_text)
    );
    assert!(stdout_of(&watch_text).contains("Token Saver Savings (Global Scope)"));
    assert!(!stdout_of(&watch_text).contains("Refreshing every"));

    let default_out = stdout_of(&run_gain(&home, &[]));
    let text_out = stdout_of(&run_gain(&home, &["--text"]));
    assert_eq!(default_out, text_out);
}

fn copy_bin_named(name: &str) -> TempDir {
    let src = bin_path();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "token-saver-alias-{}-{}-{}",
        name,
        std::process::id(),
        unique
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file_name = if src.extension().is_some() {
        format!("{}.exe", name)
    } else {
        name.to_string()
    };
    let dst = dir.join(file_name);
    let tmp = dir.join(format!(
        "{}.tmp",
        dst.file_name().unwrap().to_string_lossy()
    ));
    std::fs::copy(&src, &tmp).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perm = std::fs::metadata(&tmp).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&tmp, perm).unwrap();
    }
    std::fs::rename(&tmp, &dst).unwrap();
    TempDir::new(dst, dir)
}

#[test]
fn gain_tks_alias_and_invoked_names() {
    let home = temp_home("alias");
    let tks = copy_bin_named("tks");

    let help = run_cmd(&tks, &home, &["--help"], None);
    assert_ok(&help);
    let err = stderr_of(&help);
    assert!(err.contains("Usage:\n  tks [flags]"), "{}", err);
    assert!(err.contains("tks gain [flags]"), "{}", err);
    assert!(!err.contains("token-saver"), "{}", err);

    let env_help = run_cmd(&tks, &home, &["env", "--help"], None);
    assert_ok(&env_help);
    assert!(
        stderr_of(&env_help).contains("Usage: tks env"),
        "{}",
        stderr_of(&env_help)
    );

    let gain_help = run_cmd(&tks, &home, &["gain", "--help"], None);
    assert_ok(&gain_help);
    assert!(
        stderr_of(&gain_help).contains("Usage: tks gain [OPTIONS]"),
        "{}",
        stderr_of(&gain_help)
    );

    let bad = run_cmd(&tks, &home, &["gain", "--bogus"], None);
    assert_eq!(bad.status.code(), Some(2));
    let err = stderr_of(&bad);
    assert!(
        err.starts_with("tks: flag provided but not defined"),
        "{}",
        err
    );
    assert!(err.contains("Usage: tks gain [OPTIONS]"), "{}", err);

    let upper = copy_bin_named("TKS");
    let upper_help = run_cmd(&upper, &home, &["--help"], None);
    assert_ok(&upper_help);
    assert!(
        stderr_of(&upper_help).contains("Usage:\n  tks [flags]"),
        "{}",
        stderr_of(&upper_help)
    );

    let original = run_cmd(&bin_path(), &home, &["--help"], None);
    assert_ok(&original);
    let err = stderr_of(&original);
    assert!(err.contains("Usage:\n  token-saver [flags]"), "{}", err);
    assert!(err.contains("token-saver gain [flags]"), "{}", err);
}
#[cfg(unix)]
fn run_gain_reset_in_pty(home: &Path, input: &str) -> (String, i32) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let bin = bin_path();
    let bin_c = CString::new(bin.as_os_str().as_bytes()).unwrap();
    let gain_c = CString::new("gain").unwrap();
    let reset_c = CString::new("--reset").unwrap();
    let mut home_env_bytes = b"HOME=".to_vec();
    home_env_bytes.extend_from_slice(home.as_os_str().as_bytes());
    let home_env = CString::new(home_env_bytes).unwrap();
    let argv = [
        bin_c.as_ptr(),
        gain_c.as_ptr(),
        reset_c.as_ptr(),
        std::ptr::null(),
    ];
    let envp = [home_env.as_ptr(), std::ptr::null()];

    let mut master: libc::c_int = -1;
    let pid = unsafe {
        libc::forkpty(
            &mut master,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    assert!(
        pid >= 0,
        "forkpty failed: {}",
        std::io::Error::last_os_error()
    );
    if pid == 0 {
        unsafe {
            libc::execve(bin_c.as_ptr(), argv.as_ptr(), envp.as_ptr());
            libc::_exit(127);
        }
    }

    let mut output = Vec::new();
    let prompt = b"Continue? [y/N] ";
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut saw_prompt = false;
    while std::time::Instant::now() < deadline {
        let mut pfd = libc::pollfd {
            fd: master,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 100) };
        if rc > 0 {
            let mut buf = [0u8; 1024];
            let n = unsafe { libc::read(master, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n > 0 {
                output.extend_from_slice(&buf[..n as usize]);
                if output.windows(prompt.len()).any(|w| w == prompt) {
                    saw_prompt = true;
                    break;
                }
            } else {
                break;
            }
        }
    }
    assert!(
        saw_prompt,
        "prompt not observed before exit: {}",
        String::from_utf8_lossy(&output)
    );

    let bytes = input.as_bytes();
    let mut written = 0;
    while written < bytes.len() {
        let n = unsafe {
            libc::write(
                master,
                bytes[written..].as_ptr() as *const libc::c_void,
                bytes.len() - written,
            )
        };
        assert!(
            n > 0,
            "write to pty failed: {}",
            std::io::Error::last_os_error()
        );
        written += n as usize;
    }

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        let mut pfd = libc::pollfd {
            fd: master,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 100) };
        if rc > 0 {
            let mut buf = [0u8; 1024];
            let n = unsafe { libc::read(master, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n > 0 {
                output.extend_from_slice(&buf[..n as usize]);
                continue;
            }
            break;
        }
    }

    unsafe {
        libc::close(master);
    }
    let mut status: libc::c_int = 0;
    let waited = unsafe { libc::waitpid(pid, &mut status, 0) };
    assert_eq!(
        waited,
        pid,
        "waitpid failed: {}",
        std::io::Error::last_os_error()
    );
    let code = if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else {
        -1
    };
    (String::from_utf8_lossy(&output).into_owned(), code)
}

#[cfg(unix)]
#[test]
fn gain_reset_interactive_prompt_yes_no_and_empty() {
    let now = Local::now().timestamp();
    let cases = [
        ("y\n", true, "Savings stats reset."),
        ("yes\n", true, "Savings stats reset."),
        ("n\n", false, "Aborted."),
        ("\n", false, "Aborted."),
    ];
    for (input, should_reset, expected) in cases {
        let home = temp_home("reset-pty");
        write_log_lines(
            &home,
            &[entry_json(
                now,
                "/w",
                vec![result("r", "Bash", "git status", 400, 100, "git_status")],
            )],
        );
        let log = log_path(&home);
        let before = std::fs::read_to_string(&log).unwrap();
        assert!(!before.is_empty());

        let (output, code) = run_gain_reset_in_pty(&home, input);
        assert_eq!(code, 0, "input {:?}: {}", input, output);
        assert!(
            output.contains("Continue? [y/N]"),
            "input {:?}: {}",
            input,
            output
        );
        assert!(output.contains(expected), "input {:?}: {}", input, output);
        if should_reset {
            assert_eq!(
                std::fs::read_to_string(&log).unwrap(),
                "",
                "input {:?}: log not cleared",
                input
            );
        } else {
            assert_eq!(
                std::fs::read_to_string(&log).unwrap(),
                before,
                "input {:?}: log changed",
                input
            );
        }
    }
}
#[cfg(unix)]
#[test]
fn gain_reset_interactive_rejects_other_answers_and_eof() {
    let now = Local::now().timestamp();
    for input in ["YES\n", "no\n", "maybe\n", "Yes\n", "\u{4}"] {
        let home = temp_home("reset-pty-invalid");
        write_log_lines(
            &home,
            &[entry_json(
                now,
                "/w",
                vec![result("r", "Bash", "git status", 400, 100, "git_status")],
            )],
        );
        let log = log_path(&home);
        let before = std::fs::read_to_string(&log).unwrap();

        let (output, code) = run_gain_reset_in_pty(&home, input);
        assert_eq!(code, 0, "input {:?}: {}", input, output);
        assert!(
            output.contains("Continue? [y/N]"),
            "input {:?}: {}",
            input,
            output
        );
        assert!(output.contains("Aborted."), "input {:?}: {}", input, output);
        assert!(
            !output.contains("Savings stats reset."),
            "input {:?}: {}",
            input,
            output
        );
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            before,
            "input {:?}: log changed",
            input
        );
    }
}

#[cfg(unix)]
#[test]
fn gain_reset_interactive_reports_reset_failure() {
    let base = temp_home("reset-pty-fail");
    let root = base.parent().unwrap();

    let blocked_home = root.join("blocked-home");
    std::fs::write(&blocked_home, b"not a directory").unwrap();
    let (output, code) = run_gain_reset_in_pty(&blocked_home, "y\n");
    assert_eq!(code, 1, "{}", output);
    assert!(output.contains("Continue? [y/N]"), "{}", output);
    assert!(output.contains("cannot create"), "{}", output);
    assert!(!output.contains("Savings stats reset."), "{}", output);
    assert_eq!(
        std::fs::read_to_string(&blocked_home).unwrap(),
        "not a directory"
    );

    let home = temp_home("reset-pty-log-dir");
    let log = log_path(&home);
    std::fs::create_dir_all(&log).unwrap();
    let (output, code) = run_gain_reset_in_pty(&home, "y\n");
    assert_eq!(code, 1, "{}", output);
    assert!(output.contains("Continue? [y/N]"), "{}", output);
    assert!(output.contains("cannot reset"), "{}", output);
    assert!(!output.contains("Savings stats reset."), "{}", output);
    assert!(log.is_dir());
}

fn project_scope(name: &str) -> (TempDir, PathBuf) {
    let home = temp_home(name);
    let scope = home.parent().unwrap().join("project");
    std::fs::create_dir_all(&scope).unwrap();
    (home, std::fs::canonicalize(&scope).unwrap())
}

fn old_entry_without_cwd(ts: i64, cmd: &str) -> String {
    json!({
        "ts": ts,
        "path": "/v1/responses",
        "tool_results": [result("old", "Bash", cmd, 400, 100, "git_status")],
        "total_original_chars": 400,
        "total_compacted_chars": 100,
        "total_saving_pct": 75,
        "level": 2
    })
    .to_string()
}

#[test]
fn gain_project_scope_excludes_parent_directory() {
    let (home, scope) = project_scope("project-parent-scope");
    let parent = std::fs::canonicalize(scope.parent().unwrap()).unwrap();
    let parent_s = parent.to_string_lossy().into_owned();
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            &parent_s,
            vec![result("p", "Bash", "parentcmd", 400, 100, "git_status")],
        )],
    );
    let out = run_gain_in(&home, &["--project"], &scope);
    assert_ok(&out);
    let text = stdout_of(&out);
    assert!(
        text.contains("No tracking data for this project."),
        "{}",
        text
    );
    assert!(!text.contains("parentcmd"), "{}", text);
}

#[test]
fn gain_project_empty_global_log_suggests_token_saver() {
    let (home, scope) = project_scope("project-empty-global");
    let out = run_gain_in(&home, &["--project"], &scope);
    assert_ok(&out);
    let text = stdout_of(&out);
    let scope_s = scope.to_string_lossy();
    assert!(
        text.contains("No tracking data for this project."),
        "{}",
        text
    );
    assert!(text.contains(&format!("Scope: {}", scope_s)), "{}", text);
    assert!(text.contains("Run Codex through token-saver"), "{}", text);
    assert!(!text.contains("No tracking data yet."), "{}", text);
}

#[test]
fn gain_project_empty_log_with_only_missing_cwd_records() {
    let (home, scope) = project_scope("project-missing-cwd");
    let now = Local::now().timestamp();
    write_log_lines(&home, &[old_entry_without_cwd(now, "git status")]);
    let out = run_gain_in(&home, &["--project"], &scope);
    assert_ok(&out);
    let text = stdout_of(&out);
    assert!(
        text.contains("No tracking data for this project."),
        "{}",
        text
    );
    assert!(
        text.contains("1 recorded requests have no cwd, so --project cannot include them."),
        "{}",
        text
    );
    assert!(
        text.contains("New Codex requests through token-saver will record cwd."),
        "{}",
        text
    );
    assert!(!text.contains("No tracking data yet."), "{}", text);
}

#[test]
fn gain_project_empty_log_explains_other_project_scope() {
    let (home, scope) = project_scope("project-outside-only");
    let outside = home.parent().unwrap().join("other");
    std::fs::create_dir_all(&outside).unwrap();
    let outside_s = std::fs::canonicalize(&outside)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            &outside_s,
            vec![result("x", "Bash", "git status", 400, 100, "git_status")],
        )],
    );
    let out = run_gain_in(&home, &["--project"], &scope);
    assert_ok(&out);
    let text = stdout_of(&out);
    assert!(
        text.contains("No tracking data for this project."),
        "{}",
        text
    );
    assert!(
        text.contains("1 recorded requests are outside this project scope."),
        "{}",
        text
    );
    assert!(!text.contains("have no cwd"), "{}", text);
    assert!(!text.contains("No tracking data yet."), "{}", text);
}

#[test]
fn gain_project_empty_log_reports_outside_and_missing_cwd_counts() {
    let (home, scope) = project_scope("project-outside-and-missing-cwd");
    let outside = home.parent().unwrap().join("other");
    std::fs::create_dir_all(&outside).unwrap();
    let outside_s = std::fs::canonicalize(&outside)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[
            old_entry_without_cwd(now, "git status"),
            entry_json(
                now + 1,
                &outside_s,
                vec![result("x", "Bash", "pytest", 400, 100, "pytest")],
            ),
        ],
    );
    let out = run_gain_in(&home, &["--project"], &scope);
    assert_ok(&out);
    let text = stdout_of(&out);
    assert!(
        text.contains("No tracking data for this project."),
        "{}",
        text
    );
    assert!(
        text.contains("2 recorded requests are outside this project scope."),
        "{}",
        text
    );
    assert!(
        text.contains("1 of them have no cwd and are excluded from --project."),
        "{}",
        text
    );
    assert!(!text.contains("No tracking data yet."), "{}", text);
}

#[test]
fn gain_json_keeps_summary_fields_and_adds_cache_guard_counts() {
    let home = temp_home("cache-guard-json");
    let now = Local::now().timestamp();
    let rewritten = json!({
        "ts": now,
        "path": "/v1/responses",
        "tool_results": [result("r1", "Bash", "git status", 400, 100, "git_status")],
        "total_original_chars": 400,
        "total_compacted_chars": 100,
        "total_saving_pct": 75,
        "level": 2,
        "cwd": "/w",
        "rewritten": true,
        "rewrite_saved_chars": 80,
        "history_frozen": true
    })
    .to_string();
    let bypassed = json!({
        "ts": now + 1,
        "path": "/v1/responses",
        "tool_results": [],
        "total_original_chars": 0,
        "total_compacted_chars": 0,
        "total_saving_pct": 0,
        "level": 2,
        "cwd": "/w",
        "cache_bypassed": true,
        "history_frozen": true
    })
    .to_string();
    write_log_lines(&home, &[rewritten, bypassed]);

    let json_out = run_gain(&home, &["--format", "json"]);
    assert_ok(&json_out);
    let parsed: Value = serde_json::from_str(&stdout_of(&json_out)).unwrap();
    let summary = &parsed["summary"];
    assert_eq!(summary["total_commands"], 1);
    assert_eq!(summary["total_original_chars"], 400);
    assert_eq!(summary["total_compacted_chars"], 100);
    assert!(summary.get("prompt_tokens").is_some());
    assert!(summary.get("cached_tokens").is_some());
    assert!(summary.get("cache_hit_pct").is_some());
    assert_eq!(summary["rewritten_requests"], 1);
    assert_eq!(summary["cache_bypassed_requests"], 1);
    assert_eq!(summary["history_frozen_requests"], 2);
    assert_eq!(summary["below_threshold_requests"], 0);
    assert_eq!(summary["rewrite_failed_requests"], 0);
}

#[test]
fn gain_old_log_without_cache_fields_still_loads() {
    let home = temp_home("old-cache-fields");
    let old = r#"{"ts":1750000000,"path":"/v1/responses","tool_results":[{"tool_use_id":"a","tool_name":"Bash","input_summary":"git status","original_chars":400,"compacted_chars":100,"saving_pct":75,"compactor":"git_status"}],"total_original_chars":400,"total_compacted_chars":100,"total_saving_pct":75,"level":2}"#.to_string();
    write_log_lines(&home, &[old]);
    let json_out = run_gain(&home, &["--format", "json"]);
    assert_ok(&json_out);
    let parsed: Value = serde_json::from_str(&stdout_of(&json_out)).unwrap();
    assert_eq!(parsed["summary"]["total_commands"], 1);
    assert_eq!(parsed["summary"]["rewritten_requests"], 0);
    assert_eq!(parsed["summary"]["cache_bypassed_requests"], 0);
    assert_eq!(parsed["summary"]["history_frozen_requests"], 0);
}

#[test]
fn gain_failures_groups_by_primary_command() {
    let home = temp_home("primary-failures");
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            "/w",
            vec![result(
                "r1",
                "Bash",
                "cd /very/long/path && git status; echo ===X; ls",
                100,
                100,
                "passthrough",
            )],
        )],
    );
    let failures = stdout_of(&run_gain(&home, &["--failures"]));
    let top = failures
        .split("Recent Passthrough")
        .next()
        .expect("top commands section");
    assert!(top.contains("git status"), "{}", failures);
    assert!(!top.contains("cd /very/long/path"), "{}", failures);

    let failures_json = run_gain(&home, &["--failures", "--format", "json"]);
    assert_ok(&failures_json);
    let parsed: Value = serde_json::from_str(&stdout_of(&failures_json)).unwrap();
    assert!(parsed["by_command"].as_array().unwrap().len() >= 1);
    let primary = parsed["by_primary_command"].as_array().unwrap();
    assert!(
        primary.iter().any(|row| row["name"] == "git status"),
        "{}",
        parsed
    );
}

#[test]
fn gain_failures_all_commands_lists_every_primary_group() {
    let home = temp_home("all-commands");
    let now = Local::now().timestamp();
    let mut results = Vec::new();
    for i in 0..12 {
        results.push(result(
            &format!("r{i}"),
            "Bash",
            &format!("tool{i:02} run"),
            40,
            40,
            "passthrough",
        ));
    }
    write_log_lines(&home, &[entry_json(now, "/w", results)]);

    let top = stdout_of(&run_gain(&home, &["--failures"]));
    let top_section = top
        .split("Recent Passthrough")
        .next()
        .expect("top commands section");
    let shown = (0..12)
        .filter(|i| top_section.contains(&format!("tool{i:02}")))
        .count();
    assert_eq!(shown, 10, "{}", top);

    let all = stdout_of(&run_gain(&home, &["--failures", "--all-commands"]));
    let all_section = all
        .split("Recent Passthrough")
        .next()
        .expect("all commands section");
    for i in 0..12 {
        assert!(all_section.contains(&format!("tool{i:02}")), "{}", all);
    }
}

#[test]
fn gain_failures_groups_by_chars_and_reason() {
    let home = temp_home("failures-chars-reason");
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            "/w",
            vec![
                result_with_reason(
                    "r1",
                    "Bash",
                    "echo hi",
                    40,
                    40,
                    "passthrough",
                    "unmatched_short",
                ),
                result_with_reason(
                    "r2",
                    "Bash",
                    "echo hi",
                    40,
                    40,
                    "passthrough",
                    "unmatched_short",
                ),
                result_with_reason(
                    "r3",
                    "Bash",
                    "echo hi",
                    40,
                    40,
                    "passthrough",
                    "unmatched_short",
                ),
                result_with_reason(
                    "r4",
                    "Bash",
                    "python3 dump_payload.py --output json",
                    40000,
                    40000,
                    "passthrough",
                    "json/invalid",
                ),
                result("r5", "Bash", "git diff", 100, 100, "passthrough"),
                result("r6", "Bash", "git status", 400, 100, "git_status/error"),
            ],
        )],
    );

    let text = stdout_of(&run_gain(&home, &["--failures"]));
    let freq = text
        .split("Top Commands (by chars)")
        .next()
        .expect("frequency section");
    let chars = text
        .split("Top Commands (by chars)")
        .nth(1)
        .and_then(|rest| rest.split("By Reason").next())
        .expect("chars section");
    let reasons = text
        .split("By Reason")
        .nth(1)
        .and_then(|rest| rest.split("Recent Passthrough").next())
        .expect("reason section");
    assert!(
        freq.find("echo hi").unwrap() < freq.find("python3").unwrap(),
        "{}",
        text
    );
    assert!(
        chars.find("python3").unwrap() < chars.find("echo hi").unwrap(),
        "{}",
        text
    );
    assert!(reasons.contains("unmatched_short"), "{}", text);
    assert!(reasons.contains("json/invalid"), "{}", text);
    assert!(reasons.contains("unspecified"), "{}", text);
    assert!(!reasons.contains("git_status/error"), "{}", text);

    let parsed: Value = serde_json::from_str(&stdout_of(&run_gain(
        &home,
        &["--failures", "--format", "json"],
    )))
    .unwrap();
    assert_eq!(parsed["total"], 5);
    assert!(!parsed["by_command"].as_array().unwrap().is_empty());
    assert!(!parsed["by_primary_command"].as_array().unwrap().is_empty());
    let by_chars = parsed["by_primary_command_chars"].as_array().unwrap();
    assert_eq!(by_chars[0]["name"], "python3");
    assert_eq!(by_chars[0]["original_chars"], 40000);
    let by_reason = parsed["by_reason"].as_array().unwrap();
    assert!(
        by_reason
            .iter()
            .any(|row| row["name"] == "unmatched_short" && row["count"] == 3),
        "{}",
        parsed
    );
    assert!(
        by_reason
            .iter()
            .any(|row| row["name"] == "json/invalid" && row["count"] == 1),
        "{}",
        parsed
    );
    assert!(
        by_reason
            .iter()
            .any(|row| row["name"] == "unspecified" && row["count"] == 1),
        "{}",
        parsed
    );
    assert_eq!(parsed["error_fallback_total"], 1);
}

#[test]
fn gain_reads_current_log_and_rotated_archives() {
    let home = temp_home("gain-archives");
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            "/w",
            vec![result("cur", "Bash", "git status", 400, 100, "git_status")],
        )],
    );
    let archive = home.join(".cache/token-saver/proxy.jsonl.1");
    std::fs::write(
        &archive,
        format!(
            "{}\n",
            entry_json(
                now,
                "/w",
                vec![result("arc", "Bash", "git diff", 200, 50, "git_diff")],
            )
        ),
    )
    .unwrap();

    let parsed: Value =
        serde_json::from_str(&stdout_of(&run_gain(&home, &["--format", "json"]))).unwrap();
    assert_eq!(parsed["summary"]["total_commands"], 2);
}

#[test]
fn gain_reset_clears_current_log_and_archives() {
    let home = temp_home("reset-archives");
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            "/w",
            vec![result("cur", "Bash", "git status", 400, 100, "git_status")],
        )],
    );
    let dir = home.join(".cache/token-saver");
    std::fs::write(dir.join("proxy.jsonl.1"), "{}\n").unwrap();
    std::fs::write(dir.join("proxy.jsonl.2"), "{}\n").unwrap();

    let reset = run_gain(&home, &["--reset", "--yes"]);
    assert_ok(&reset);
    assert_eq!(
        std::fs::read_to_string(dir.join("proxy.jsonl")).unwrap(),
        ""
    );
    assert!(!dir.join("proxy.jsonl.1").exists());
    assert!(!dir.join("proxy.jsonl.2").exists());
    let parsed: Value =
        serde_json::from_str(&stdout_of(&run_gain(&home, &["--format", "json"]))).unwrap();
    assert_eq!(parsed["summary"]["total_commands"], 0);
}

#[test]
fn gain_text_explains_prompt_cache_hit_rate() {
    let home = temp_home("cache-hit-note");
    let now = Local::now().timestamp();
    write_log_lines(
        &home,
        &[entry_json(
            now,
            "/w",
            vec![result("r1", "Bash", "git status", 400, 100, "git_status")],
        )],
    );
    let text = stdout_of(&run_gain(&home, &[]));
    assert!(
        text.contains(
            "Prompt cache hit includes the first turn and later turns that add new tool output."
        ),
        "{}",
        text
    );
}
