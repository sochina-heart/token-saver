use super::match_cmd::*;
use super::util::*;
use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn bash_ctx(cmd: &str) -> Context {
    Context::with_command(cmd)
}

fn compact_with(c: &dyn Compactor, raw: &str, cmd: &str) -> String {
    c.compact(raw, &bash_ctx(cmd)).unwrap()
}

fn to_crlf(s: &str) -> String {
    s.replace('\n', "\r\n")
}

struct FakeCompactor {
    name: &'static str,
    matches: bool,
    output: String,
    err: Option<String>,
    called: Option<Arc<AtomicBool>>,
}

impl Compactor for FakeCompactor {
    fn name(&self) -> &'static str {
        self.name
    }
    fn matches(&self, _tool_name: &str, _tool_input: &ToolInput) -> bool {
        self.matches
    }
    fn compact(&self, _raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        if let Some(c) = &self.called {
            c.store(true, Ordering::SeqCst);
        }
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        Ok(self.output.clone())
    }
}

#[test]
fn registry_first_match_wins() {
    let r = Registry::default_registry();
    let res = r.compact(
        "Bash",
        &json!({"command": "git status"})
            .as_object()
            .unwrap()
            .clone(),
        "On branch main\n\nnothing to commit\n",
    );
    assert_eq!(res.compactor_name, "git_status");

    let res = r.compact(
        "Bash",
        &json!({"command": "git diff"}).as_object().unwrap().clone(),
        "diff --git a/f b/f\nindex aaa..bbb 100644\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n",
    );
    assert_eq!(res.compactor_name, "git_diff");

    let res = r.compact(
        "Bash",
        &json!({"command": "ls -la"}).as_object().unwrap().clone(),
        "total 8\n",
    );
    assert_eq!(res.compactor_name, "ls");

    let res = r.compact(
        "Bash",
        &json!({"command": "grep -rn foo ."})
            .as_object()
            .unwrap()
            .clone(),
        "src/a.rs:10:foo bar\n",
    );
    assert_eq!(res.compactor_name, "grep");

    let res = r.compact(
        "Grep",
        &json!({"pattern": "foo"}).as_object().unwrap().clone(),
        "src/a.rs:10:foo bar\n",
    );
    assert_eq!(res.compactor_name, "passthrough");

    for (cmd, want) in [
        ("git show HEAD", "git_show"),
        ("git log --oneline", "git_log"),
        ("git branch -a", "git_branch"),
        ("git reflog", "git_reflog"),
        ("git stash list", "git_stash"),
    ] {
        let res = r.compact(
            "Bash",
            &json!({"command": cmd}).as_object().unwrap().clone(),
            "",
        );
        assert_eq!(res.compactor_name, want, "cmd {}", cmd);
    }

    let res = r.compact(
        "Bash",
        &json!({"command": "find . -name '*.go'"})
            .as_object()
            .unwrap()
            .clone(),
        "./src/main.go\n./src/lib.go\n",
    );
    assert_eq!(res.compactor_name, "find");

    let res = r.compact(
        "Bash",
        &json!({"command": "tree"}).as_object().unwrap().clone(),
        ".\n\u{251c}\u{2500}\u{2500} file.txt\n\n1 directory, 1 file\n",
    );
    assert_eq!(res.compactor_name, "tree");

    let res = r.compact(
        "Read",
        &json!({"file_path": "/tmp/foo.rs"})
            .as_object()
            .unwrap()
            .clone(),
        "fn main() {}\n",
    );
    assert_eq!(res.compactor_name, "passthrough");
    assert!(!res.changed);
}

struct PanicInCompactCompactor;

impl Compactor for PanicInCompactCompactor {
    fn name(&self) -> &'static str {
        "panic_compact"
    }
    fn matches(&self, _tool_name: &str, _tool_input: &ToolInput) -> bool {
        true
    }
    fn compact(&self, _raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        panic!("synthetic compact panic")
    }
}

struct PanicInMatchesCompactor;

impl Compactor for PanicInMatchesCompactor {
    fn name(&self) -> &'static str {
        "panic_match"
    }
    fn matches(&self, _tool_name: &str, _tool_input: &ToolInput) -> bool {
        panic!("synthetic matches panic")
    }
    fn compact(&self, _raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        Ok("unreachable".to_string())
    }
}

#[test]
fn registry_panicking_compactor_falls_back_to_raw() {
    let raw = "raw output\n";

    let r = Registry::new(vec![Box::new(PanicInCompactCompactor)]);
    let res = r.compact("Bash", &ToolInput::new(), raw);
    assert_eq!(res.output, raw);
    assert_eq!(res.compactor_name, "panic_compact/error");
    assert!(!res.changed);

    let r = Registry::new(vec![Box::new(PanicInMatchesCompactor)]);
    let res = r.compact("Bash", &ToolInput::new(), raw);
    assert_eq!(res.output, raw);
    assert_eq!(res.compactor_name, "panic_match/error");
    assert!(!res.changed);
}

#[test]
fn registry_passthrough_and_errors() {
    let r = Registry::default_registry();
    let res = r.compact("UnknownTool", &ToolInput::new(), "some output");
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, "some output");

    let r = Registry::new(vec![Box::new(FakeCompactor {
        name: "boom",
        matches: true,
        output: "x".to_string(),
        err: Some("synthetic failure".to_string()),
        called: None,
    })]);
    let raw = "raw output\n";
    let res = r.compact("Bash", &ToolInput::new(), raw);
    assert_eq!(res.output, raw);
    assert_eq!(res.compactor_name, "boom/error");
    assert!(!res.changed);

    let r = Registry::new(vec![Box::new(FakeCompactor {
        name: "expander",
        matches: true,
        output: "this output is much longer than the input".to_string(),
        err: None,
        called: None,
    })]);
    let res = r.compact("Bash", &ToolInput::new(), "short\n");
    assert_eq!(res.output, "short\n");
    assert_eq!(res.compactor_name, "expander");
    assert!(!res.changed);

    let second_called = Arc::new(AtomicBool::new(false));
    let r = Registry::new(vec![
        Box::new(FakeCompactor {
            name: "first",
            matches: true,
            output: "compacted by first\n".to_string(),
            err: None,
            called: None,
        }),
        Box::new(FakeCompactor {
            name: "second",
            matches: true,
            output: "compacted by second\n".to_string(),
            err: None,
            called: Some(second_called.clone()),
        }),
    ]);
    let res = r.compact(
        "Bash",
        &ToolInput::new(),
        "long raw input that exceeds compacted length\n",
    );
    assert_eq!(res.compactor_name, "first");
    assert!(!second_called.load(Ordering::SeqCst));
}

#[test]
fn match_command_cases() {
    let tests: Vec<(&str, &str, &str, bool)> = vec![
        ("git status", "git", "status", true),
        ("git diff --staged", "git", "diff", true),
        ("git log", "git", "status", false),
        ("ls -la", "ls", "", true),
        ("ls -la /tmp", "ls", "", true),
        ("FOO=bar git status", "git", "status", true),
        ("GIT_PAGER=cat git diff", "git", "diff", true),
        ("cd /tmp && git status", "git", "status", true),
        ("cd foo && cd bar && ls -la", "ls", "", true),
        ("git status | head", "git", "status", true),
        ("git diff | wc -l", "git", "diff", false),
        ("/usr/bin/git status", "git", "status", true),
        ("echo hello; git status", "git", "status", false),
        ("echo hi ; rg pattern .", "rg", "", false),
        ("rg -n PATTERN file || true", "rg", "", false),
        ("echo start; mvn test", "mvn", "", false),
        ("cat pom.xml", "cat", "", true),
        ("sed -n '1,80p' src/main/java/App.java", "sed", "", true),
        ("tail -n 40 src/main.rs", "tail", "", true),
        ("tail -n 200 app.log", "tail", "", true),
        ("mvn -q test", "mvn", "", true),
        ("./mvnw package", "mvnw", "", true),
        ("mvnd verify", "mvnd", "", true),
        ("rtk mvn test", "mvn", "", true),
        ("grep foo bar", "git", "status", false),
        ("", "git", "status", false),
        ("find . -name '*.go'", "find", "", true),
        ("find /src -type f", "find", "", true),
        ("tree -L 3", "tree", "", true),
        ("rg -n pattern .", "rg", "", true),
        ("grep -rn pattern .", "grep", "", true),
        ("git -C /repo status", "git", "status", true),
        ("git -C ../other log", "git", "log", true),
        ("git -c user.name=X commit", "git", "commit", true),
        ("git --git-dir /repo/.git status", "git", "status", true),
        ("git --work-tree /repo status", "git", "status", true),
        ("git --namespace foo log", "git", "log", true),
        ("git -C /repo stash list", "git", "stash", true),
        ("git --git-dir=/repo/.git status", "git", "status", true),
        ("git -c user.email=x@y log", "git", "log", true),
        ("GIT_PAGER=cat git -C /repo diff", "git", "diff", true),
        ("git -C /repo status", "git", "log", false),
    ];
    for (cmd, prog, sub, want) in tests {
        assert_eq!(
            match_command(cmd, prog, sub),
            want,
            "MatchCommand({:?},{:?},{:?})",
            cmd,
            prog,
            sub
        );
    }
}

#[test]
fn match_command_pipeline_routing() {
    // Only a single producer followed by head/tail/grep/rg narrowing is accepted.
    let tests: Vec<(&str, &str, bool)> = vec![
        ("find . -name '*.go' | xargs grep foo", "grep", false),
        ("find . -name '*.go' | xargs grep foo", "find", false),
        (
            "find /p -type f -name '*.ts' -o -name '*.tsx' | xargs grep PATTERN",
            "grep",
            false,
        ),
        ("find . | xargs -I {} grep PATTERN {}", "grep", false),
        ("find . | xargs -n 1 grep PATTERN", "grep", false),
        ("find . | xargs --max-procs 4 grep PATTERN", "grep", false),
        (
            "find . | xargs --no-run-if-empty grep PATTERN",
            "grep",
            false,
        ),
        ("find . | sort | xargs grep foo", "grep", false),
        ("find . | xargs grep foo | head -10", "grep", false),
        ("git diff | wc -l", "git", false),
        ("ls -la | wc", "ls", false),
        ("grep -r foo . | head -10", "grep", true),
        ("find . -name '*.go' | sort | head -n 80", "find", false),
        ("find . | sed 's|^./||' | sort | head", "find", false),
        ("git status | head", "git", true),
        ("rg -n PATTERN file || true", "rg", false),
        (
            "find . -name '*.go' | xargs grep PATTERN || true",
            "grep",
            false,
        ),
        ("echo hi ; rg pattern .", "rg", false),
        ("echo hello; git status", "git", false),
        ("grep \"a|b\" file | head", "grep", true),
    ];
    for (cmd, prog, want) in tests {
        assert_eq!(match_command(cmd, prog, ""), want, "cmd {:?}", cmd);
    }
}

#[test]
fn shell_split_cases() {
    let cases = [
        ("git status", 2),
        ("git diff --staged", 3),
        ("FOO=bar git status", 3),
        ("echo \"hello world\"", 2),
        ("echo 'hello world'", 2),
        ("ls -la /path\\ with\\ spaces", 3),
    ];
    for (input, want) in cases {
        assert_eq!(shell_split(input).len(), want, "input {:?}", input);
    }
}

#[test]
fn util_truncate_compact_path_human_size() {
    assert_eq!(truncate_line("short line", 150, ""), "short line");
    let s = "a".repeat(200);
    let got = truncate_line(&s, 150, "");
    assert!(got.chars().count() <= 153);
    assert!(got.ends_with("..."));
    let line = format!("{}MATCH{}", "x".repeat(100), "z".repeat(100));
    let got = truncate_line(&line, 50, "MATCH");
    assert!(got.contains("MATCH"));
    let got = truncate_line(&s, 50, "NOTHERE");
    assert!(got.chars().count() <= 53);

    assert_eq!(compact_path("src/main.go", 60), "src/main.go");
    let long = "/very/deeply/nested/directory/structure/with/long/path/file.go";
    let got = compact_path(long, 30);
    assert!(got.len() <= 60);
    assert!(got.contains("..."));
    assert!(got.ends_with("file.go"));
    assert_eq!(compact_path("/a/b", 3), "/a/b");

    assert_eq!(human_size(500), "500");
    assert!(human_size(2048).ends_with('K'));
    assert!(human_size(2 * 1024 * 1024).ends_with('M'));
    assert!(human_size(3 * 1024 * 1024 * 1024).ends_with('G'));
}

#[test]
fn compact_path_list_groups_by_dir() {
    let input = vec![
        "src/foo.go".to_string(),
        "src/bar.go".to_string(),
        "internal/baz.go".to_string(),
    ];
    let out = super::compact_grep::compact_path_list(&input);
    assert!(out.contains("3 files"));
    assert!(out.contains("src/"));
    assert!(out.contains("internal/"));
}

#[test]
fn ls_recursive_compact_and_plain() {
    let input = ".:\ntotal 8\ndrwxr-xr-x 2 user group 4096 Apr 1 10:00 src\n-rw-r--r-- 1 user group  512 Apr 1 10:00 README.md\n\n./src:\ntotal 4\n-rw-r--r-- 1 user group 1024 Apr 1 10:00 main.go\n-rw-r--r-- 1 user group 2048 Apr 1 10:00 util.go\n";
    let out = compact_with(&LsCompactor, input, "ls -laR");
    assert!(!out.contains("drwxr-xr-x"));
    assert!(out.contains("main.go"));

    let input = "./src:\nmain.go\nutil.go\n\n./test:\nfoo_test.go\n";
    let out = compact_with(&LsCompactor, input, "ls -R");
    assert!(out.contains("src/"), "{}", out);
    assert!(out.contains("  - main.go"), "{}", out);
    assert!(out.contains("test/"), "{}", out);
    assert!(out.contains("  - foo_test.go"), "{}", out);
}

#[test]
fn grep_no_double_count_and_global_footer() {
    let mut b = String::new();
    for _ in 1..=60 {
        b.push_str("src/big.go:1:match\n");
    }
    let out = compact_with(&GrepCompactor, &b, "grep match .");
    assert_eq!(out.matches("+50 more").count(), 1, "{}", out);
    assert!(!out.contains("hidden ("), "{}", out);
    assert!(!out.contains("more matches in"), "{}", out);

    let mut b = String::new();
    for i in 0..60 {
        for ln in 0..5 {
            b.push_str(&format!("packages/excalidraw/src/components/Widget{:02}/handler.tsx:{}:  return processMatchedValue(input, options);\n", i, 10 + ln));
        }
    }
    let out = compact_with(&GrepCompactor, &b, "grep -rn processMatched .");
    assert!(out.contains("more matches in"), "{}", out);
    assert!(out.contains("hidden (10):"), "{}", out);
}

#[test]
fn tree_compact_cap_match() {
    let input = ".\n\u{251c}\u{2500}\u{2500} src\n\u{2502}   \u{251c}\u{2500}\u{2500} main.rs\n\u{2502}   \u{2514}\u{2500}\u{2500} lib.rs\n\u{2514}\u{2500}\u{2500} tests\n    \u{2514}\u{2500}\u{2500} test.rs\n\n2 directories, 3 files\n";
    let c = TreeCompactor;
    let out = compact_with(&c, input, "tree");
    assert!(!out.contains("directories"));
    assert!(!out.contains("files"));
    assert!(out.contains("main.rs"));
    assert!(out.contains("\u{251c}\u{2500}\u{2500}"));

    let mut b = String::from(".\n");
    for i in 0..300 {
        b.push_str(&format!("\u{251c}\u{2500}\u{2500} file{}.txt\n", i));
    }
    b.push_str("\n0 directories, 300 files\n");
    let out = c.compact(&b, &Context::default()).unwrap();
    assert!(out.contains("+") || out.contains("more"));

    assert!(c.matches(
        "Bash",
        &json!({"command": "tree"}).as_object().unwrap().clone()
    ));
    assert!(c.matches(
        "Bash",
        &json!({"command": "tree -L 3"}).as_object().unwrap().clone()
    ));
    assert!(!c.matches(
        "Bash",
        &json!({"command": "ls -la"}).as_object().unwrap().clone()
    ));
}

#[test]
fn git_status_compact_and_match() {
    let input = "On branch main\nYour branch is ahead of 'origin/main' by 2 commits.\n  (use \"git push\" to publish your local commits)\n\nChanges to be committed:\n  (use \"git restore --staged <file>...\" to unstage)\n\tnew file:   src/main.rs\n\tmodified:   src/lib.rs\n\tmodified:   Cargo.toml\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n\tmodified:   README.md\n\nUntracked files:\n  (use \"git add <file>...\" to include in what will be committed)\n\ttmp/debug.log\n\ttmp/test.txt\n\n";
    let c = GitStatusCompactor;
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("On branch main"));
    for h in [
        "Changes to be committed:",
        "Changes not staged for commit:",
        "Untracked files:",
    ] {
        assert!(out.contains(h));
    }
    for e in [
        "new file:   src/main.rs",
        "modified:   src/lib.rs",
        "modified:   Cargo.toml",
        "modified:   README.md",
    ] {
        assert!(out.contains(e));
    }
    assert!(out.contains("untracked:  tmp/debug.log"));
    assert!(!out.contains("use \"git"));
    assert!(!out.contains("Your branch is ahead"));

    let clean = "On branch main\nYour branch is up to date with 'origin/main'.\n\nnothing to commit, working tree clean\n";
    let out = c.compact(clean, &Context::default()).unwrap();
    assert!(out.contains("On branch main"));
    assert!(out.contains("nothing to commit, working tree clean"));
    assert!(!out.contains("Your branch is up to date"));

    let ansi = "\x1b[1mOn branch main\x1b[0m\n\nnothing to commit, working tree clean\n";
    let out = c.compact(ansi, &Context::default()).unwrap();
    assert!(!out.contains("\x1b"));

    for cmd in [
        "git status --porcelain",
        "git status --porcelain=v1",
        "git status --porcelain=v2",
        "git status -s",
        "git status --short",
        "git status -sb",
        "git status -bs",
        "cd /tmp && git status --porcelain",
        "GIT_PAGER=cat git status -s",
    ] {
        assert!(
            !c.matches(
                "Bash",
                &json!({"command": cmd}).as_object().unwrap().clone()
            ),
            "cmd {}",
            cmd
        );
    }

    let mut b = String::from("On branch main\n\nUntracked files:\n");
    for _ in 0..25 {
        b.push_str("\tfilexxx.go\n");
    }
    let out = c.compact(&b, &Context::default()).unwrap();
    assert!(out.contains("... +10 more"));

    let unicode = "On branch main\n\nChanges to be committed:\n  (use \"git restore --staged <file>...\" to unstage)\n\tmodified:   src/\u{0444}\u{0430}\u{0439}\u{043b}.go\n\tnew file:   docs/\u{0e2a}\u{0e27}\u{0e31}\u{0e2a}\u{0e14}\u{0e35}.md\n\trenamed:    old.txt -> \u{65b0}\u{6587}\u{4ef6}.txt\n\nUntracked files:\n  (use \"git add <file>...\" to include in what will be committed)\n\t\u{1f680}-rocket.sh\n\t\u{0442}\u{0435}\u{0441}\u{0442}.log\n";
    let out = c.compact(unicode, &Context::default()).unwrap();
    for want in [
        "\u{0444}\u{0430}\u{0439}\u{043b}.go",
        "\u{0e2a}\u{0e27}\u{0e31}\u{0e2a}\u{0e14}\u{0e35}.md",
        "\u{65b0}\u{6587}\u{4ef6}.txt",
        "\u{1f680}-rocket.sh",
        "\u{0442}\u{0435}\u{0441}\u{0442}.log",
    ] {
        assert!(out.contains(want), "missing {}", want);
    }

    let unmerged = "On branch main\nYou have unmerged paths.\n  (fix conflicts and run \"git commit\")\n\nUnmerged paths:\n  (use \"git add <file>...\" to mark resolution)\n\tboth modified:   src/a.go\n\tboth added:      src/b.go\n";
    let out = c.compact(unmerged, &Context::default()).unwrap();
    assert!(out.contains("Unmerged paths:"));
    assert!(out.contains("both modified:   src/a.go"));
    assert!(out.contains("both added:      src/b.go"));

    let detached =
        "HEAD detached at abc1234\n\nChanges not staged for commit:\n\tmodified:   x.go\n";
    let out = c.compact(detached, &Context::default()).unwrap();
    assert!(out.contains("HEAD detached at abc1234"));

    for (total, want) in [
        (16usize, Some("... +1 more")),
        (22, Some("... +7 more")),
        (15, None),
    ] {
        let mut b = String::from("On branch main\n\nUntracked files:\n");
        for i in 0..total {
            b.push_str(&format!("\tf{:02}.go\n", i));
        }
        let out = c.compact(&b, &Context::default()).unwrap();
        match want {
            Some(w) => assert!(out.contains(w), "total {} got {}", total, out),
            None => assert!(!out.contains("more"), "total {} got {}", total, out),
        }
    }

    let match_cases = [
        ("Bash", json!({"command": "git status"}), true),
        ("Bash", json!({"command": "cd /tmp && git status"}), true),
        ("Bash", json!({"command": "GIT_PAGER=cat git status"}), true),
        ("Bash", json!({"command": "git status --porcelain"}), false),
        ("Bash", json!({"command": "git status -s"}), false),
        ("Bash", json!({"command": "git status --short"}), false),
        ("Bash", json!({"command": "git status -sb"}), false),
        ("Bash", json!({"command": "git status -bs"}), false),
        (
            "Bash",
            json!({"command": "git status --porcelain=v2"}),
            false,
        ),
        ("Bash", json!({"command": "git diff"}), false),
        ("Read", json!({"file_path": "/tmp/foo"}), false),
    ];
    for (tool, input, want) in match_cases {
        assert_eq!(c.matches(tool, input.as_object().unwrap()), want);
    }
}

#[test]
fn format_gap_cases() {
    let c = GitStatusCompactor;
    let input = "On branch main\nChanges to be committed:\n  (use \"git restore --staged <file>...\" to unstage)\n\trenamed:    old.go -> new.go\n\tmodified:   other.go\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("renamed:    old.go -> new.go"));
    assert!(!out.contains("(use \"git restore"));

    let input = "On branch main\nChanges not staged for commit:\n\ttypechange: link-was-file\n\tmodified:   other.go\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("typechange: link-was-file"));

    let input = "On branch main\nChanges not staged for commit:\n\tmodified:   vendor/lib (modified content)\n\tmodified:   vendor/other (untracked content)\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("modified:   vendor/lib"));
    assert!(out.contains("modified:   vendor/other"));

    let input = "HEAD detached at abc1234\nnothing to commit, working tree clean\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("HEAD detached at abc1234"));

    let d = GitDiffCompactor;
    let input = "diff --combined file.txt\nindex 111,222..333\n--- a/file.txt\n+++ b/file.txt\n@@@ -1,2 -1,2 +1,3 @@@\n  common line\n- left only\n -right only\n++resolved\n";
    let out = d.compact(input, &Context::default()).unwrap();
    for want in [
        "@@@ -1,2 -1,2 +1,3 @@@",
        "++resolved",
        "- left only",
        " -right only",
    ] {
        assert!(out.contains(want), "missing {} in {}", want, out);
    }

    let input = "diff --git a/img.png b/img.png\nindex 111..222\nBinary files a/img.png and b/img.png differ\n";
    let out = d.compact(input, &Context::default()).unwrap();
    assert!(out.contains("Binary files a/img.png and b/img.png differ"));

    let input = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\nindex 111..222\n--- a/run.sh\n+++ b/run.sh\n@@ -1 +1 @@\n-echo a\n+echo b\n";
    let out = d.compact(input, &Context::default()).unwrap();
    assert!(out.contains("old mode 100644") && out.contains("new mode 100755"));

    let lg = GitLogCompactor;
    let input = "abc1234 (HEAD -> main, origin/main, tag: v1.0) feat: ship\ndef5678 fix: bug\n";
    let out = lg
        .compact(input, &bash_ctx("git log --oneline --decorate"))
        .unwrap();
    assert!(out.contains("(HEAD -> main, origin/main, tag: v1.0)"));

    let input = "* abc1234 feat: main\n|\\\n| * def5678 feat: branch\n|/\n* 1111111 earlier\n";
    let out = lg
        .compact(input, &bash_ctx("git log --oneline --graph"))
        .unwrap();
    for want in ["abc1234", "def5678", "1111111"] {
        assert!(out.contains(want), "missing {} in {}", want, out);
    }

    let sh = GitShowCompactor;
    let input = "tag v1.0\nTagger: Test <t@e>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\nRelease 1.0\n\ncommit abc1234567\nAuthor: Test <t@e>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\n    subject\n";
    let out = sh.compact(input, &Context::default()).unwrap();
    for want in [
        "tag v1.0",
        "Tagger: Test",
        "Release 1.0",
        "commit abc1234567",
        "subject",
    ] {
        assert!(out.contains(want), "missing {} in {}", want, out);
    }

    let br = GitBranchCompactor;
    let input = "  feature/a            abc1234 subject a\n+ feature/b            def5678 subject b\n* main                 111aaaa latest\n";
    let out = br.compact(input, &Context::default()).unwrap();
    assert!(out.contains("+ feature/b"));
    assert!(out.contains("* main"));
    let input = "* (HEAD detached at abc1234) abc1234 subject\n  main                       def5678 latest\n";
    let out = br.compact(input, &Context::default()).unwrap();
    assert!(out.contains("(HEAD detached at abc1234)"));

    let rl = GitReflogCompactor;
    let input = "abc1234 refs/heads/main@{0}: commit: feat: ship\ndef5678 refs/heads/main@{1}: commit: earlier\n";
    let out = rl
        .compact(input, &bash_ctx("git reflog show main"))
        .unwrap();
    for want in ["refs/heads/main@{0}", "refs/heads/main@{1}"] {
        assert!(out.contains(want));
    }

    let st = GitStashCompactor;
    let input = "stash@{0}: WIP on main: fix: inner: thing\nstash@{1}: On feature/x: refactor: extract helper\n";
    let out = st.compact(input, &Context::default()).unwrap();
    for want in ["fix: inner: thing", "refactor: extract helper"] {
        assert!(out.contains(want));
    }
}

#[test]
fn crlf_handling() {
    let input = to_crlf("On branch main\n\nChanges to be committed:\n\tmodified:   src/main.go\n\tnew file:   src/util.go\n");
    let out = GitStatusCompactor
        .compact(&input, &Context::default())
        .unwrap();
    for want in [
        "On branch main",
        "src/main.go",
        "src/util.go",
        "Changes to be committed:",
    ] {
        assert!(out.contains(want), "missing {}", want);
    }

    let input = to_crlf(
        "diff --git a/x b/x\nindex 111..222 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n",
    );
    let out = GitDiffCompactor
        .compact(&input, &Context::default())
        .unwrap();
    assert!(!out.contains("diff --git"));
    assert!(!out.contains("index 111"));
    for want in ["--- a/x", "+++ b/x", "@@ -1 +1 @@", "-old", "+new"] {
        assert!(out.contains(want));
    }

    let mut sb = String::new();
    for i in 0..25 {
        sb.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    let input = to_crlf(&sb);
    let out = GitLogCompactor
        .compact(&input, &bash_ctx("git log --oneline"))
        .unwrap();
    assert!(out.contains("... +5 more commits"), "got {}", out);

    let input = to_crlf("commit abc1234\nAuthor: X <x@e>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\n    subject\n\ndiff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n");
    let out = GitShowCompactor
        .compact(&input, &Context::default())
        .unwrap();
    assert!(out.contains("commit abc1234") && out.contains("subject"));
    assert!(!out.contains("diff --git"));

    let input = to_crlf("* main                abc1234 [origin/main] latest\n  feature/x           def5678 wip\n  remotes/origin/HEAD -> origin/main\n  remotes/origin/main abc1234 latest\n");
    let out = GitBranchCompactor
        .compact(&input, &Context::default())
        .unwrap();
    assert!(!out.contains("/HEAD -> "));
    assert!(out.contains("* main"));

    let mut sb = String::new();
    for i in 0..25 {
        sb.push_str(&format!("abc{:05} HEAD@{{{}}}: commit: msg {}\n", i, i, i));
    }
    let input = to_crlf(&sb);
    let out = GitReflogCompactor
        .compact(&input, &bash_ctx("git reflog"))
        .unwrap();
    assert!(out.contains("... +5 more reflog entries"), "got {}", out);

    let mut sb = String::new();
    for i in 0..25 {
        sb.push_str(&format!(
            "stash@{{{}}}: WIP on main: abc{:05} subject {}\n",
            i, i, i
        ));
    }
    let input = to_crlf(&sb);
    let out = GitStashCompactor
        .compact(&input, &Context::default())
        .unwrap();
    assert!(out.contains("... +5 more stashes"), "got {}", out);
}
#[test]
fn git_diff_tests() {
    let c = GitDiffCompactor;
    let input = "diff --git a/src/main.rs b/src/main.rs\nindex abc1234..def5678 100644\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -10,6 +10,7 @@ fn main() {\n     let config = Config::load()?;\n+    let logger = Logger::new();\n     let app = App::new(config);\n     app.run()?;\ndiff --git a/Cargo.toml b/Cargo.toml\nindex 1111111..2222222 100644\n--- a/Cargo.toml\n+++ b/Cargo.toml\n@@ -8,3 +8,4 @@ edition = \"2021\"\n [dependencies]\n anyhow = \"1.0\"\n+log = \"0.4\"\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(!out.contains("diff --git"));
    assert!(!out.contains("index abc1234"));
    assert!(out.contains("--- a/src/main.rs"));
    assert!(out.contains("+++ b/src/main.rs"));
    assert!(out.contains("@@"));
    assert!(out.contains("+    let logger = Logger::new();"));
    assert!(out.contains("+log = \"0.4\""));

    let input = "diff --git a/script.sh b/script.sh\nold mode 100644\nnew mode 100755\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("old mode 100644") && out.contains("new mode 100755"));

    let input = "diff --git a/file.txt b/file.txt\nold mode 100644\nnew mode 100644\n--- a/file.txt\n+++ b/file.txt\n@@ -1 +1 @@\n-old\n+new\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(!out.contains("mode 100644"));
    assert!(out.contains("-old") && out.contains("+new"));

    assert!(!c.matches(
        "Bash",
        &json!({"command": "git diff --stat"})
            .as_object()
            .unwrap()
            .clone()
    ));
    assert!(!c.matches(
        "Bash",
        &json!({"command": "git diff --name-only"})
            .as_object()
            .unwrap()
            .clone()
    ));

    let input = "diff --git a/logo.png b/logo.png\nindex abc1234..def5678 100644\nBinary files a/logo.png and b/logo.png differ\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("Binary files a/logo.png and b/logo.png differ"));

    let input = "diff --git a/new.txt b/new.txt\nnew file mode 100644\nindex 0000000..e69de29\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hello\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("new file mode 100644"));
    assert!(!out.contains("index 0000000"));

    let input = "diff --git a/old.txt b/old.txt\ndeleted file mode 100644\nindex e69de29..0000000\n--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("deleted file mode 100644"));

    let input = "diff --git a/old/path.go b/new/path.go\nsimilarity index 98%\nrename from old/path.go\nrename to new/path.go\nindex abc1234..def5678 100644\n--- a/old/path.go\n+++ b/new/path.go\n@@ -1 +1 @@\n-old line\n+new line\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(!out.contains("similarity index"));
    assert!(out.contains("rename from old/path.go") && out.contains("rename to new/path.go"));

    let input = "diff --git a/x b/x\n\x1b[1mindex 111..222 100644\x1b[0m\n\x1b[31m--- a/x\x1b[0m\n\x1b[32m+++ b/x\x1b[0m\n@@ -1 +1 @@\n\x1b[31m-old\x1b[0m\n\x1b[32m+new\x1b[0m\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(!out.contains("\x1b["));
    assert!(out.contains("-old") && out.contains("+new"));

    assert_eq!(c.compact("", &Context::default()).unwrap(), "");

    let input = "diff --git a/x b/x\nindex 111..222 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("\\ No newline at end of file"));

    for cmd in ["git diff", "git diff --staged", "git diff HEAD~3"] {
        assert!(c.matches(
            "Bash",
            &json!({"command": cmd}).as_object().unwrap().clone()
        ));
    }
}

fn diff_with_exact_stripped_lines(context_lines: usize) -> String {
    let mut lines = vec![
        "diff --git a/f.txt b/f.txt".to_string(),
        "index 1111111..2222222 100644".to_string(),
        "--- a/f.txt".to_string(),
        "+++ b/f.txt".to_string(),
        "@@ -1,156 +1,156 @@".to_string(),
    ];
    for i in 0..context_lines {
        lines.push(format!(" context {}", i));
    }
    lines.push("+added line".to_string());
    let mut s = lines.join("\n");
    s.push('\n');
    s
}

fn long_change_diff(pairs: usize) -> String {
    let mut s = String::from(concat!(
        "diff --git a/big.txt b/big.txt\n",
        "index 1111111..2222222 100644\n",
        "--- a/big.txt\n",
        "+++ b/big.txt\n",
        "@@ -1,200 +1,200 @@\n",
    ));
    for i in 0..pairs {
        s.push_str(&format!("-old {}\n+new {}\n", i, i));
    }
    s
}

fn many_file_diff(files: usize, context_per_file: usize) -> String {
    let mut s = String::new();
    for f in 0..files {
        s.push_str(&format!("diff --git a/f{}.txt b/f{}.txt\n", f, f));
        s.push_str(&format!("--- a/f{}.txt\n+++ b/f{}.txt\n", f, f));
        s.push_str("@@ -1,5 +1,5 @@\n");
        for c in 0..context_per_file {
            s.push_str(&format!(" context {} {}\n", f, c));
        }
        s.push_str(&format!("-old {}\n+new {}\n", f, f));
    }
    s
}

fn context_only_long_diff(files: usize, context_per_file: usize) -> String {
    let mut s = String::new();
    for f in 0..files {
        s.push_str(&format!("diff --git a/f{}.txt b/f{}.txt\n", f, f));
        s.push_str(&format!("--- a/f{}.txt\n+++ b/f{}.txt\n", f, f));
        s.push_str("@@ -1,5 +1,5 @@\n");
        for c in 0..context_per_file {
            s.push_str(&format!(" context {} {}\n", f, c));
        }
    }
    s
}

#[test]
fn git_diff_short_keeps_context_and_no_newline_marker() {
    let input = concat!(
        "diff --git a/a.txt b/a.txt\n",
        "index 1111111..2222222 100644\n",
        "similarity index 90%\n",
        "rename from a.txt\n",
        "rename to b.txt\n",
        "--- a/a.txt\n",
        "+++ b/b.txt\n",
        "@@ -1,2 +1,2 @@\n",
        " context line\n",
        "-old line\n",
        "\\ No newline at end of file\n",
        "+new line\n",
    );
    let out = GitDiffCompactor
        .compact(input, &Context::default())
        .unwrap();
    for gone in ["diff --git", "index 1111111", "similarity index"] {
        assert!(!out.contains(gone), "unexpected {} in {}", gone, out);
    }
    for want in [
        "--- a/a.txt",
        "+++ b/b.txt",
        "@@ -1,2 +1,2 @@",
        " context line",
        "\\ No newline at end of file",
        "-old line",
        "+new line",
    ] {
        assert!(out.contains(want), "missing {} in {}", want, out);
    }
}

#[test]
fn git_diff_threshold_boundary_keeps_or_drops_context() {
    let at_limit = diff_with_exact_stripped_lines(156);
    let out = GitDiffCompactor
        .compact(&at_limit, &Context::default())
        .unwrap();
    assert!(out.contains(" context 0"), "{}", out);
    assert!(out.contains(" context 155"), "{}", out);
    assert!(out.contains("+added line"), "{}", out);
    assert!(!out.contains("more diff lines"), "{}", out);

    let over_limit = diff_with_exact_stripped_lines(157);
    let out = GitDiffCompactor
        .compact(&over_limit, &Context::default())
        .unwrap();
    assert!(!out.contains(" context 0"), "{}", out);
    for want in [
        "--- a/f.txt",
        "+++ b/f.txt",
        "@@ -1,156 +1,156 @@",
        "+added line",
    ] {
        assert!(out.contains(want), "missing {} in {}", want, out);
    }
    assert!(!out.contains("more diff lines"), "{}", out);
}

#[test]
fn git_diff_long_single_file_line_cap() {
    let input = long_change_diff(100);
    let out = GitDiffCompactor
        .compact(&input, &Context::default())
        .unwrap();
    assert!(out.contains("... +123 more diff lines"), "{}", out);
    assert!(!out.contains("more files"), "{}", out);
    assert!(out.contains("-old 0"), "{}", out);
    assert!(!out.contains("+new 99"), "{}", out);
    assert_eq!(out.lines().count(), 81);
    assert!(out.len() <= input.len());
}

#[test]
fn git_diff_long_file_count_cap() {
    let input = many_file_diff(22, 3);
    let out = GitDiffCompactor
        .compact(&input, &Context::default())
        .unwrap();
    assert!(out.contains("... +2 more files"), "{}", out);
    assert!(!out.contains("more diff lines"), "{}", out);
    assert!(out.contains("f0.txt"), "{}", out);
    assert!(out.contains("f19.txt"), "{}", out);
    assert!(!out.contains("f20.txt"), "{}", out);
    assert!(!out.contains("f21.txt"), "{}", out);
    assert!(out.len() <= input.len());
}

#[test]
fn git_diff_long_preserves_special_headers_per_file() {
    let mut input = long_change_diff(100);
    input.push_str(concat!(
        "diff --git a/logo.png b/logo.png\n",
        "index 3333333..4444444 100644\n",
        "Binary files a/logo.png and b/logo.png differ\n",
        "diff --git a/old/path.go b/new/path.go\n",
        "similarity index 98%\n",
        "rename from old/path.go\n",
        "rename to new/path.go\n",
        "index 5555555..6666666 100644\n",
        "--- a/old/path.go\n",
        "+++ b/new/path.go\n",
        "@@ -1 +1 @@\n",
        "-old line\n",
        "+new line\n",
        "diff --git a/new.txt b/new.txt\n",
        "new file mode 100644\n",
        "index 0000000..e69de29\n",
        "--- /dev/null\n",
        "+++ b/new.txt\n",
        "@@ -0,0 +1 @@\n",
        "+hello\n",
        "diff --git a/old.txt b/old.txt\n",
        "deleted file mode 100644\n",
        "index e69de29..0000000\n",
        "--- a/old.txt\n",
        "+++ /dev/null\n",
        "@@ -1 +0,0 @@\n",
        "-gone\n",
    ));
    let out = GitDiffCompactor
        .compact(&input, &Context::default())
        .unwrap();
    let footer = "... +123 more diff lines";
    assert!(out.contains(footer), "{}", out);
    for want in [
        "Binary files a/logo.png and b/logo.png differ",
        "rename from old/path.go",
        "rename to new/path.go",
        "new file mode 100644",
        "deleted file mode 100644",
    ] {
        assert!(out.contains(want), "missing {} in {}", want, out);
    }
    let footer_pos = out.find(footer).unwrap();
    let binary_pos = out.find("Binary files a/logo.png").unwrap();
    assert!(footer_pos < binary_pos, "{}", out);
    assert_eq!(out.matches(footer).count(), 1, "{}", out);
    assert!(out.len() <= input.len());
}

#[test]
fn git_diff_context_only_long_is_bounded_and_never_expands() {
    let input = context_only_long_diff(25, 5);
    let out = GitDiffCompactor
        .compact(&input, &Context::default())
        .unwrap();
    assert!(out.contains("... +5 more files"), "{}", out);
    assert!(!out.contains(" context "), "{}", out);
    assert!(!out.contains("more diff lines"), "{}", out);
    assert!(out.len() <= input.len());

    let mut fallback = String::from("--- a\n+++ b\n");
    for _ in 0..79 {
        fallback.push_str(" ctx\n");
    }
    fallback.push_str("--- c\n+++ d\n");
    for _ in 0..78 {
        fallback.push_str(" ctx\n");
    }
    assert_eq!(fallback.lines().count(), 161);
    let out = GitDiffCompactor
        .compact(&fallback, &Context::default())
        .unwrap();
    assert_eq!(out, fallback);
    assert!(out.len() <= fallback.len());
}

#[test]
fn git_diff_levels_scale_thresholds() {
    let raw = {
        let mut s = String::from(concat!(
            "diff --git a/f.txt b/f.txt\n",
            "index 1111111..2222222 100644\n",
            "--- a/f.txt\n",
            "+++ b/f.txt\n",
            "@@ -1,200 +1,200 @@\n",
        ));
        for i in 0..5 {
            s.push_str(&format!(" context {}\n", i));
        }
        for i in 0..100 {
            s.push_str(&format!("-old {}\n+new {}\n", i, i));
        }
        s
    };
    let l1 = compact_at(1, "git diff", &raw);
    let l2 = compact_at(2, "git diff", &raw);
    let l3 = compact_at(3, "git diff", &raw);
    let l4 = compact_at(4, "git diff", &raw);
    for res in [&l1, &l2, &l3, &l4] {
        assert_eq!(res.compactor_name, "git_diff");
        assert!(res.output.len() <= raw.len());
    }
    assert_eq!(l1.output.lines().count(), 208);
    assert!(l1.output.contains(" context 0"), "{}", l1.output);
    assert_eq!(l2.output.lines().count(), 81);
    assert!(!l2.output.contains(" context 0"), "{}", l2.output);
    assert_eq!(l3.output.lines().count(), 41);
    assert_eq!(l4.output.lines().count(), 41);
    assert!(l1.output.lines().count() > l2.output.lines().count());
    assert!(l2.output.lines().count() > l3.output.lines().count());
    assert_eq!(l3.output.lines().count(), l4.output.lines().count());

    let many = many_file_diff(22, 3);
    let m1 = compact_at(1, "git diff", &many);
    let m2 = compact_at(2, "git diff", &many);
    let m3 = compact_at(3, "git diff", &many);
    let m4 = compact_at(4, "git diff", &many);
    for res in [&m1, &m2, &m3, &m4] {
        assert_eq!(res.compactor_name, "git_diff");
        assert!(res.output.len() <= many.len());
    }
    assert!(!m1.output.contains("more files"), "{}", m1.output);
    assert!(m1.output.contains(" context 0 0"), "{}", m1.output);
    assert!(m2.output.contains("... +2 more files"), "{}", m2.output);
    assert!(m2.output.contains("f19.txt"), "{}", m2.output);
    assert!(!m2.output.contains("f20.txt"), "{}", m2.output);
    assert!(m3.output.contains("... +12 more files"), "{}", m3.output);
    assert!(m3.output.contains("f9.txt"), "{}", m3.output);
    assert!(!m3.output.contains("f10.txt"), "{}", m3.output);
    assert!(m4.output.contains("... +12 more files"), "{}", m4.output);
}

#[test]
fn diff_command_uses_unified_diff_compactor() {
    let short = "--- a.txt\n+++ b.txt\n@@ -1,2 +1,2 @@\n context\n-old\n+new\n";
    let ctx = Context::with_command("diff -u a.txt b.txt");
    let res = compact_at(2, "diff -u a.txt b.txt", short);
    assert_eq!(res.compactor_name, "diff");
    assert_eq!(res.output, compact_unified_diff(short, &ctx));
    assert!(res.output.contains(" context"));
    assert!(res.output.contains("-old") && res.output.contains("+new"));

    let mut long = String::from("--- a.txt\n+++ b.txt\n@@ -1,200 +1,200 @@\n");
    for i in 0..100 {
        long.push_str(&format!(" context {}\n-old {}\n+new {}\n", i, i, i));
    }
    let res = compact_at(2, "diff -u a.txt b.txt", &long);
    assert_eq!(res.compactor_name, "diff");
    assert_eq!(res.output, compact_unified_diff(&long, &ctx));
    assert!(!res.output.contains(" context "), "{}", res.output);
    for want in [
        "--- a.txt",
        "+++ b.txt",
        "@@ -1,200 +1,200 @@",
        "-old 0",
        "+new 0",
    ] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(
        res.output.contains("... +123 more diff lines"),
        "{}",
        res.output
    );
    assert!(res.output.len() <= long.len());
}

#[test]
fn git_show_blob_keeps_long_source_and_commit_diff_compacts() {
    let mut blob = String::new();
    for i in 0..220 {
        blob.push_str(&format!("fn line_{}() {{}}\n", i));
    }
    let res = compact_at(2, "git show HEAD:src/main.rs", &blob);
    assert_eq!(res.compactor_name, "git_show");
    assert_eq!(res.output, blob);
    assert!(!res.changed);

    let diff = concat!(
        "commit abc1234\n",
        "Author: Test <t@e>\n",
        "\n",
        "    feat: add greeting\n",
        "\n",
        "diff --git a/src/main.rs b/src/main.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/src/main.rs\n",
        "+++ b/src/main.rs\n",
        "@@ -1 +1,2 @@\n",
        " fn main() {}\n",
        "+// hi\n",
    );
    let res = compact_at(2, "git show HEAD", diff);
    assert_eq!(res.compactor_name, "git_show");
    assert!(res.changed);
    assert!(res.output.contains("commit abc1234"));
    assert!(res.output.contains("+// hi"));
    assert!(!res.output.contains("diff --git"));
    assert!(!res.output.contains("index 1111111"));
}

#[test]
fn git_show_blob_markdown_dash_headers_stay_raw() {
    let mut blob = String::from("--- title ---\n+++ extra +++\n");
    for i in 0..220 {
        blob.push_str(&format!("markdown line {}\n", i));
    }
    blob.push_str("tail-marker\n");
    let res = compact_at(2, "git show HEAD:notes.md", &blob);
    assert_eq!(res.compactor_name, "git_show");
    assert_eq!(res.output, blob);
    assert!(!res.changed);
    assert!(!res.output.contains("more diff lines"));
    assert!(res.output.ends_with("tail-marker\n"));
}

#[test]
fn git_show_blob_rust_dash_headers_stay_raw() {
    let mut blob = String::from("--- a/notes.rs\n+++ b/notes.rs\n");
    for i in 0..220 {
        blob.push_str(&format!("fn f_{}() {{}}\n", i));
    }
    blob.push_str("tail-marker\n");
    let res = compact_at(2, "git show HEAD:notes.rs", &blob);
    assert_eq!(res.compactor_name, "git_show");
    assert_eq!(res.output, blob);
    assert!(!res.changed);
}

#[test]
fn git_show_blob_with_git_c_and_colon_and_separator() {
    let mut blob = String::from("--- title ---\n+++ extra +++\n");
    for i in 0..220 {
        blob.push_str(&format!("markdown line {}\n", i));
    }
    blob.push_str("tail-marker\n");
    for cmd in ["git -C /repo show HEAD:notes.md", "git show :notes.md"] {
        let res = compact_at(2, cmd, &blob);
        assert_eq!(res.compactor_name, "git_show", "cmd {}", cmd);
        assert_eq!(res.output, blob, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }

    let diff = concat!(
        "commit abc1234\n",
        "diff --git a/notes.md b/notes.md\n",
        "index 1111111..2222222 100644\n",
        "--- a/notes.md\n",
        "+++ b/notes.md\n",
        "@@ -1 +1 @@\n",
        "-old\n",
        "+new\n",
    );
    let res = compact_at(2, "git show HEAD -- notes.md", diff);
    assert_eq!(res.compactor_name, "git_show");
    assert!(res.changed);
    assert!(!res.output.contains("diff --git"));
    assert!(res.output.contains("+new"));
}

#[test]
fn git_show_colored_non_diff_preserves_ansi() {
    let colored_commit = "\x1b[33mcommit abc1234\x1b[0m\nAuthor: Test <t@e>\n\n    subject\n";
    let res = compact_at(2, "git show HEAD", colored_commit);
    assert_eq!(res.compactor_name, "git_show");
    assert_eq!(res.output, colored_commit);
    assert!(!res.changed);
    assert!(res.output.contains("\x1b[33m"));

    let colored_blob = "\x1b[31mfn main() {}\x1b[0m\n";
    let res = compact_at(2, "git show HEAD:src/main.rs", colored_blob);
    assert_eq!(res.compactor_name, "git_show");
    assert_eq!(res.output, colored_blob);
    assert!(res.output.contains("\x1b[31m"));
}

#[test]
fn git_show_recognizes_diff_headers_and_real_hunks() {
    let cc = concat!(
        "commit abc1234\n",
        "diff --cc file.txt\n",
        "index 1111111..2222222\n",
        "--- a/file.txt\n",
        "+++ b/file.txt\n",
        "@@@ -1,1 -1,1 +1,1 @@@\n",
        " context\n",
        "- old\n",
        "++new\n",
    );
    let res = compact_at(2, "git show HEAD", cc);
    assert_eq!(res.compactor_name, "git_show");
    assert!(res.changed);
    assert!(!res.output.contains("index 1111111"));
    assert!(res.output.contains("++new"));

    let combined = concat!(
        "commit abc1234\n",
        "diff --combined file.txt\n",
        "index 3333333..4444444\n",
        "--- a/file.txt\n",
        "+++ b/file.txt\n",
        "@@@ -1,1 -1,1 +1,1 @@@\n",
        " context\n",
        "- old\n",
        "++new\n",
    );
    let res = compact_at(2, "git show HEAD", combined);
    assert_eq!(res.compactor_name, "git_show");
    assert!(res.changed);
    assert!(!res.output.contains("index 3333333"));
    assert!(res.output.contains("++new"));

    for header in ["@@ -1,3 +1,4 @@", "@@@ -1,3 -1,3 +1,4 @@@"] {
        let mut raw = format!("commit abc1234\n--- a/x\n+++ b/x\n{}\n", header);
        for i in 0..200 {
            raw.push_str(&format!(" context {}\n", i));
        }
        let res = compact_at(2, "git show HEAD", &raw);
        assert_eq!(res.compactor_name, "git_show");
        assert!(res.changed, "header {}", header);
        assert!(!res.output.contains("context 100"), "header {}", header);
        assert!(res.output.contains(header), "header {}", header);
        assert!(res.output.len() <= raw.len(), "header {}", header);
    }
}

#[test]
fn git_show_dash_headers_without_diff_markers_stay_raw() {
    let mut raw = String::from("commit abc1234\n--- a/x\n+++ b/x\n");
    for i in 0..200 {
        raw.push_str(&format!("plain line {}\n", i));
    }
    let res = compact_at(2, "git show HEAD", &raw);
    assert_eq!(res.compactor_name, "git_show");
    assert_eq!(res.output, raw);
    assert!(!res.changed);
}

#[test]
fn git_show_blob_with_non_hunk_at_at_stays_raw() {
    let mut raw = String::from("fn first() {}\n");
    for i in 0..220 {
        if i == 100 {
            raw.push_str("@@ not a hunk\n");
        }
        raw.push_str(&format!("fn line_{}() {{}}\n", i));
    }
    raw.push_str("tail-marker\n");
    for cmd in ["git show HEAD:notes.rs", "git show HEAD"] {
        let res = compact_at(2, cmd, &raw);
        assert_eq!(res.compactor_name, "git_show", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
        assert!(!res.output.contains("more diff lines"), "cmd {}", cmd);
        assert!(res.output.ends_with("tail-marker\n"), "cmd {}", cmd);
    }
}

#[test]
fn git_show_invalid_markers_are_not_diff() {
    let cases = [
        (
            "lone ---",
            "commit abc1234\n---\nindex 1111111..2222222 100644\nplain\n",
        ),
        (
            "lone +++",
            "commit abc1234\n+++\nindex 1111111..2222222 100644\nplain\n",
        ),
        (
            "---xxx",
            "commit abc1234\n---xxx\nindex 1111111..2222222 100644\nplain\n",
        ),
        (
            "+++yyy",
            "commit abc1234\n+++yyy\nindex 1111111..2222222 100644\nplain\n",
        ),
        (
            "@@",
            "commit abc1234\n@@\nindex 1111111..2222222 100644\nplain\n",
        ),
        (
            "@@foo",
            "commit abc1234\n@@foo\nindex 1111111..2222222 100644\nplain\n",
        ),
        (
            "@@@x",
            "commit abc1234\n@@@x\nindex 1111111..2222222 100644\nplain\n",
        ),
    ];
    for (label, raw) in cases {
        let res = compact_at(2, "git show HEAD", raw);
        assert_eq!(res.compactor_name, "git_show", "case {}", label);
        assert_eq!(res.output, raw, "case {}", label);
        assert!(!res.changed, "case {}", label);
    }
}

#[test]
fn git_show_strips_ansi_before_diff_detection() {
    let colored_header = concat!(
        "commit abc1234\n",
        "\x1b[1mdiff --git a/x b/x\x1b[0m\n",
        "\x1b[2mindex 1111111..2222222 100644\x1b[0m\n",
        "--- a/x\n",
        "+++ b/x\n",
        "@@ -1 +1 @@\n",
        "-old\n",
        "+new\n",
    );
    let res = compact_at(2, "git show HEAD", colored_header);
    assert_eq!(res.compactor_name, "git_show");
    assert!(res.changed);
    assert!(!res.output.contains("\x1b["));
    assert!(!res.output.contains("diff --git"));
    assert!(!res.output.contains("index 1111111"));
    assert!(res.output.contains("+new"));

    let colored_hunk = concat!(
        "commit abc1234\n",
        "--- a/x\n",
        "+++ b/x\n",
        "\x1b[36m@@ -1,3 +1,4 @@\x1b[0m\n",
        "\x1b[31m-old\x1b[0m\n",
        "\x1b[32m+new\x1b[0m\n",
    );
    let res = compact_at(2, "git show HEAD", colored_hunk);
    assert_eq!(res.compactor_name, "git_show");
    assert!(res.changed);
    assert!(!res.output.contains("\x1b["));
    assert!(res.output.contains("@@ -1,3 +1,4 @@"));
    assert!(res.output.contains("+new"));
}

#[test]
fn git_diff_show_log_flags_and_path_substrings() {
    let diff_raw = concat!(
        "diff --git a/x b/x\n",
        "index 1111111..2222222 100644\n",
        "--- a/x\n",
        "+++ b/x\n",
        "@@ -1 +1 @@\n",
        "-old\n",
        "+new\n",
    );
    for cmd in ["git diff --stat", "git diff --name-only"] {
        let res = compact_at(2, cmd, diff_raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, diff_raw, "cmd {}", cmd);
    }
    let res = compact_at(2, "git show --name-status HEAD", diff_raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, diff_raw);

    let stat = concat!(
        "commit abc1234567890\n",
        "Author: Alice <alice@example.com>\n",
        "Date:   Mon Jan 1 00:00:00 2024 +0000\n",
        "\n",
        "    fix: adjust parser\n",
        "\n",
        " src/app.rs | 2 +-\n",
        " 1 file changed, 1 insertion(+), 1 deletion(-)\n",
    );
    let res = compact_at(2, "git log --stat -n 1", stat);
    assert_eq!(res.compactor_name, "git_log");
    assert!(res.output.contains("src/app.rs | 2 +-"));
    assert!(res.output.contains("1 file changed"));
    assert!(res.output.len() <= stat.len());

    let log_raw = "commit abc1234\n\n    fix: one\n";
    let res = compact_at(2, "git log --name-only", log_raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, log_raw);

    let res = compact_at(2, "git diff -- docs/name-status.md", diff_raw);
    assert_eq!(res.compactor_name, "git_diff");
    assert!(res.changed);
    assert!(!res.output.contains("diff --git"));
    assert!(res.output.contains("+new"));

    let res = compact_at(2, "git show HEAD -- docs/stat-notes.md", diff_raw);
    assert_eq!(res.compactor_name, "git_show");
    assert!(res.changed);
    assert!(!res.output.contains("diff --git"));
    assert!(res.output.contains("+new"));

    let mut full_log = String::new();
    for i in 0..25 {
        full_log.push_str(&format!(
            "commit abc{:04}\nAuthor: Alice <alice@example.com>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\n    fix: change {}\n\n",
            i, i
        ));
    }
    let res = compact_at(2, "git log -- docs/name-only.md", &full_log);
    assert_eq!(res.compactor_name, "git_log");
    assert!(res.output.contains("... +5 more commits"), "{}", res.output);
    assert!(res.output.len() <= full_log.len());
}

#[test]
fn cmd_has_any_flag_handles_equals_and_ignores_path_substrings() {
    assert!(cmd_has_any_flag("git diff --stat=80", &["--stat"]));
    assert!(cmd_has_any_flag(
        "git log --name-only=changed",
        &["--name-only"]
    ));
    assert!(cmd_has_any_flag(
        "git show --name-status=unique HEAD",
        &["--name-status"]
    ));
    assert!(!cmd_has_any_flag("git diff -- docs/--stat", &["--stat"]));
    assert!(!cmd_has_any_flag(
        "git log -- docs/name-only.md",
        &["--name-only"]
    ));
}

#[test]
fn git_log_tests() {
    let c = GitLogCompactor;
    let mut sb = String::new();
    for i in 0..30 {
        sb.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    let input = sb.clone();
    let out = c.compact(&input, &bash_ctx("git log --oneline")).unwrap();
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(*lines.last().unwrap(), "... +10 more commits");
    assert_eq!(lines.len(), 21);

    let mut sb = String::new();
    for i in 0..50 {
        sb.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    let input50 = sb;
    for cmd in [
        "git log --oneline -n 50",
        "git log --oneline -50",
        "git log --oneline --max-count=50",
        "git log --oneline --max-count 50",
        "git log --oneline -n 100",
    ] {
        let out = c.compact(&input50, &bash_ctx(cmd)).unwrap();
        let lines: Vec<&str> = out.trim().split('\n').collect();
        assert_eq!(lines.len(), 50, "cmd {}", cmd);
        assert_eq!(lines[0], "abc00000 feat: change 0", "cmd {}", cmd);
        assert_eq!(lines[49], "abc00049 feat: change 49", "cmd {}", cmd);
        assert!(!out.contains("more commits"), "cmd {}", cmd);
    }

    for cmd in [
        "git log --oneline --grep=auth -n 100",
        "git log --oneline --author=alice",
        "git log --oneline --since=2.weeks.ago",
        "git log --oneline --until=2024-01-01",
        "git log --oneline --after=2024-01-01",
        "git log --oneline --before=2024-01-01",
        "git log --oneline -S foo",
        "git log --oneline -G regex",
        "git log --oneline --all",
        "git log --oneline --branches",
    ] {
        let out = c.compact(&input50, &bash_ctx(cmd)).unwrap();
        assert_eq!(out, input50, "cmd {}", cmd);
    }

    let mut sb = String::new();
    for i in 0..30 {
        sb.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    let out = c.compact(&sb, &bash_ctx("git log --oneline -n 5")).unwrap();
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[5], "... +25 more commits");

    let short = "abc0001 feat: one\nabc0002 feat: two\n";
    assert_eq!(
        c.compact(short, &bash_ctx("git log --oneline -5"))
            .unwrap()
            .as_str(),
        short
    );

    let mut sb = String::new();
    for i in 0..25 {
        sb.push_str(&format!("\x1b[33mabc{:05}\x1b[0m feat: change {}\n", i, i));
    }
    let out = c
        .compact(&sb, &bash_ctx("git log --oneline --color=always"))
        .unwrap();
    assert!(!out.contains("\x1b["));
    assert_eq!(
        out.trim().split('\n').next_back().unwrap(),
        "... +5 more commits"
    );

    let mut sb = String::new();
    for i in 0..20 {
        sb.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    assert_eq!(c.compact(&sb, &bash_ctx("git log --oneline")).unwrap(), sb);

    let mut sb = String::new();
    for i in 0..21 {
        sb.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    let out = c.compact(&sb, &bash_ctx("git log --oneline")).unwrap();
    assert_eq!(
        out.trim().split('\n').next_back().unwrap(),
        "... +1 more commits"
    );

    assert_eq!(c.compact("", &bash_ctx("git log --oneline")).unwrap(), "");

    let subjects = [
        "feat: \u{043f}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442} \u{043c}\u{0438}\u{0440}",
        "fix: \u{4fee}\u{590d}\u{95ee}\u{9898}",
        "docs: \u{0e2a}\u{0e27}\u{0e31}\u{0e2a}\u{0e14}\u{0e35}",
        "chore: \u{1f680} ship it",
    ];
    let mut sb = String::new();
    for i in 0..25 {
        sb.push_str(&format!("abc{:05} {}\n", i, subjects[i % 4]));
    }
    let out = c.compact(&sb, &bash_ctx("git log --oneline")).unwrap();
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(lines.len(), 21);
    assert_eq!(*lines.last().unwrap(), "... +5 more commits");
    for want in [
        "\u{043f}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}",
        "\u{4fee}\u{590d}",
        "\u{0e2a}\u{0e27}\u{0e31}\u{0e2a}\u{0e14}\u{0e35}",
        "\u{1f680}",
    ] {
        assert!(out.contains(want));
    }

    let cases = [
        ("git log --oneline", true),
        ("git log --oneline -10", true),
        ("git log --oneline --graph", true),
        ("git log --oneline | grep feat", true),
        ("git log --oneline --stat", true),
        ("git log --oneline -p", true),
        ("git log --oneline --patch", true),
        ("git log --oneline --name-only", false),
    ];
    for (cmd, want) in cases {
        assert_eq!(
            c.matches(
                "Bash",
                &json!({"command": cmd}).as_object().unwrap().clone()
            ),
            want,
            "cmd {}",
            cmd
        );
    }
}

#[test]
fn git_branch_reflog_stash_show_tests() {
    let c = GitBranchCompactor;
    let input = "  feature/x\n* main\n  old-branch\n";
    assert_eq!(c.compact(input, &Context::default()).unwrap(), input);

    let input = "* main                    abc1234 subject line\n  feature/x               def5678 other subject\n  remotes/origin/HEAD     -> origin/main\n  remotes/origin/main     abc1234 subject line\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(!out.contains("/HEAD -> "));
    for want in ["* main", "feature/x", "remotes/origin/main"] {
        assert!(out.contains(want));
    }

    let mut b = String::new();
    for i in 0..25 {
        b.push_str(&format!("  branch/{:03}  abc{:05} subject {}\n", i, i, i));
    }
    let out = c.compact(&b, &Context::default()).unwrap();
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(*lines.last().unwrap(), "... +5 more branches");
    assert_eq!(lines.len(), 21);

    let input = "\x1b[32m* main\x1b[0m                  \x1b[31mabc1234\x1b[0m subject\n  feature/x              def5678 other\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(!out.contains("\x1b["));
    assert!(out.contains("* main"));

    let input = "* main                  abc1234 [origin/main: ahead 2, behind 1] subject\n  feature/x             def5678 [origin/feature/x: gone] other\n";
    let out = c.compact(input, &Context::default()).unwrap();
    assert!(out.contains("[origin/main: ahead 2, behind 1]"));
    assert!(out.contains("[origin/feature/x: gone]"));

    let match_cases = [
        ("git branch", true),
        ("git branch -v", true),
        ("git branch -vv", true),
        ("git branch -a", true),
        ("git branch -r", true),
        ("git branch --list 'feat/*'", true),
        ("git branch -d old-branch", false),
        ("git branch -D old-branch", false),
        ("git branch -m new-name", false),
        ("git branch -M old new", false),
        ("git branch --delete old", false),
        ("git branch --set-upstream-to=origin/main", false),
        ("git branch --format='%(refname)'", false),
        ("git status", false),
    ];
    for (cmd, want) in match_cases {
        assert_eq!(
            c.matches(
                "Bash",
                &json!({"command": cmd}).as_object().unwrap().clone()
            ),
            want,
            "cmd {}",
            cmd
        );
    }

    let rl = GitReflogCompactor;
    let input = "abc1234 HEAD@{0}: commit: initial\ndef5678 HEAD@{1}: checkout: moving to main\n";
    assert_eq!(rl.compact(input, &bash_ctx("git reflog")).unwrap(), input);

    let mut sb = String::new();
    for i in 0..30 {
        sb.push_str(&format!("abc{:05} HEAD@{{{}}}: commit: msg {}\n", i, i, i));
    }
    let out = rl.compact(&sb, &bash_ctx("git reflog")).unwrap();
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(*lines.last().unwrap(), "... +10 more reflog entries");
    assert_eq!(lines.len(), 21);

    let mut sb = String::new();
    for i in 0..50 {
        sb.push_str(&format!("abc{:05} HEAD@{{{}}}: commit: msg {}\n", i, i, i));
    }
    for cmd in [
        "git reflog -n 50",
        "git reflog -50",
        "git reflog --max-count=50",
        "git reflog --max-count 50",
        "git reflog show -n50",
    ] {
        assert_eq!(rl.compact(&sb, &bash_ctx(cmd)).unwrap(), sb, "cmd {}", cmd);
    }

    let mut sb = String::new();
    for i in 0..30 {
        sb.push_str(&format!("abc{:05} HEAD@{{{}}}: commit: msg {}\n", i, i, i));
    }
    let out = rl.compact(&sb, &bash_ctx("git reflog -n 5")).unwrap();
    assert_eq!(
        out.trim().split('\n').next_back().unwrap(),
        "... +10 more reflog entries"
    );

    let mut sb = String::new();
    for i in 0..25 {
        sb.push_str(&format!(
            "\x1b[33mabc{:05}\x1b[0m HEAD@{{{}}}: commit: msg {}\n",
            i, i, i
        ));
    }
    let out = rl
        .compact(&sb, &bash_ctx("git reflog --color=always"))
        .unwrap();
    assert!(!out.contains("\x1b["));
    assert_eq!(
        out.trim().split('\n').next_back().unwrap(),
        "... +5 more reflog entries"
    );

    let rl_cases = [
        ("git reflog", true),
        ("git reflog show", true),
        ("git reflog -n 5", true),
        ("git reflog show HEAD", true),
        ("git reflog expire --expire=now --all", false),
        ("git reflog delete HEAD@{0}", false),
        ("git reflog exists HEAD", false),
        ("git log --oneline", false),
        ("git status", false),
    ];
    for (cmd, want) in rl_cases {
        assert_eq!(
            rl.matches(
                "Bash",
                &json!({"command": cmd}).as_object().unwrap().clone()
            ),
            want,
            "cmd {}",
            cmd
        );
    }

    let st = GitStashCompactor;
    let input = "stash@{0}: WIP on main: abc1234 last commit\nstash@{1}: On feature/x: work in progress\nstash@{2}: WIP on main: def5678 earlier work\n";
    assert_eq!(st.compact(input, &Context::default()).unwrap(), input);

    let mut sb = String::new();
    for i in 0..27 {
        sb.push_str(&format!(
            "stash@{{{}}}: WIP on main: abc{:05} subject {}\n",
            i, i, i
        ));
    }
    let out = st.compact(&sb, &Context::default()).unwrap();
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(*lines.last().unwrap(), "... +7 more stashes");
    assert_eq!(lines.len(), 21);

    let mut sb = String::new();
    for i in 0..25 {
        sb.push_str(&format!(
            "\x1b[33mstash@{{{}}}\x1b[0m: WIP on main: abc{:05} subject {}\n",
            i, i, i
        ));
    }
    let out = st.compact(&sb, &Context::default()).unwrap();
    assert!(!out.contains("\x1b["));
    assert_eq!(
        out.trim().split('\n').next_back().unwrap(),
        "... +5 more stashes"
    );

    let st_cases = [
        ("git stash list", true),
        ("git stash list --oneline", true),
        ("cd /repo && git stash list", true),
        ("git -C /repo stash list", true),
        ("git stash", false),
        ("git stash show", false),
        ("git stash show -p", false),
        ("git stash pop", false),
        ("git stash apply stash@{0}", false),
        ("git stash drop", false),
        ("git stash clear", false),
        ("git stash push -m 'wip'", false),
        ("git stash save 'wip'", false),
        ("git log --oneline", false),
    ];
    for (cmd, want) in st_cases {
        assert_eq!(
            st.matches(
                "Bash",
                &json!({"command": cmd}).as_object().unwrap().clone()
            ),
            want,
            "cmd {}",
            cmd
        );
    }

    let sh = GitShowCompactor;
    let input = "commit abc1234def5678\nAuthor: Test <t@e>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\n    feat: add greeting\n\n    Longer body explaining the change.\n\ndiff --git a/src/main.go b/src/main.go\nindex 1111111..2222222 100644\n--- a/src/main.go\n+++ b/src/main.go\n@@ -1 +1,2 @@\n package main\n+// hi\n";
    let out = sh.compact(input, &Context::default()).unwrap();
    for want in [
        "commit abc1234def5678",
        "Author: Test <t@e>",
        "Date:   Mon Jan 1 00:00:00 2024 +0000",
        "feat: add greeting",
        "Longer body explaining the change.",
        "--- a/src/main.go",
        "+++ b/src/main.go",
        "@@ -1 +1,2 @@",
        "+// hi",
    ] {
        assert!(out.contains(want), "missing {}", want);
    }
    assert!(!out.contains("diff --git"));
    assert!(!out.contains("index 1111111"));

    let input = "commit abc1234\nMerge: aaaa bbbb\nAuthor: Test <t@e>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\n    Merge branch 'feature'\n";
    let out = sh.compact(input, &Context::default()).unwrap();
    assert!(out.contains("Merge: aaaa bbbb"));
    assert_eq!(out, input);

    let blob = "hello world\nsecond line\n";
    assert_eq!(sh.compact(blob, &Context::default()).unwrap(), blob);

    let input = "\x1b[33mcommit abc1234\x1b[0m\nAuthor: X <x@e>\n\n    subject\n\ndiff --git a/x b/x\n\x1b[1mindex 1..2 100644\x1b[0m\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n";
    let out = sh.compact(input, &Context::default()).unwrap();
    assert!(!out.contains("\x1b["));

    let sh_cases = [
        ("git show", true),
        ("git show HEAD", true),
        ("git show abc1234", true),
        ("git show v1.0", true),
        ("git show HEAD --stat", false),
        ("git show --name-only HEAD", false),
        ("git show --name-status HEAD", false),
        ("git diff", false),
        ("git log --oneline", false),
    ];
    for (cmd, want) in sh_cases {
        assert_eq!(
            sh.matches(
                "Bash",
                &json!({"command": cmd}).as_object().unwrap().clone()
            ),
            want,
            "cmd {}",
            cmd
        );
    }
}
fn ls_long_large_fixture() -> String {
    let mut b = String::new();
    b.push_str("total 48\n");
    b.push_str("drwxr-xr-x  12 user  staff    384 Apr 15 10:30 .\n");
    b.push_str("drwxr-xr-x   5 user  staff    160 Apr 14 09:00 ..\n");
    b.push_str("drwxr-xr-x   3 user  staff     96 Apr 15 10:30 .git\n");
    b.push_str("drwxr-xr-x   4 user  staff    128 Apr 15 10:30 src\n");
    b.push_str("drwxr-xr-x   2 user  staff     64 Apr 15 10:30 tests\n");
    b.push_str("-rw-r--r--   1 user  staff   1680 Apr 15 10:30 Cargo.toml\n");
    b.push_str("-rw-r--r--   1 user  staff  49312 Apr 15 10:30 Cargo.lock\n");
    b.push_str("-rw-r--r--   1 user  staff   3584 Apr 15 10:30 README.md\n");
    b.push_str("lrwxr-xr-x   1 user  staff     12 Apr 15 10:30 link.txt -> target.txt\n");
    for i in 0..20 {
        b.push_str(&format!(
            "-rw-r--r--   1 user  staff   {:4} Apr 15 10:30 extra{:02}.txt\n",
            100 * (i + 1),
            i
        ));
    }
    b
}

#[test]
fn ls_long_tests() {
    let input = ls_long_large_fixture();
    let c = LsCompactor;
    let out = compact_with(&c, &input, "ls -la");
    assert!(!out.contains(".git/"));
    assert!(out.contains("src/"));
    assert!(out.contains("Cargo.toml"));
    assert!(out.contains("Cargo.toml  1680"), "{}", out);
    assert!(out.contains("Cargo.lock  49312"), "{}", out);
    assert!(out.contains("link.txt \u{2192} target.txt"), "{}", out);
    assert!(!out.contains("\n./") && !out.starts_with("./"));
    assert!(!out.contains("total "));
    assert!(!out.contains("drwxr") && !out.contains("-rw-r"));
    assert!(!out.contains(" user ") && !out.contains(" staff "));

    let input = "total 48\ndrwxr-xr-x  12 user  staff    384 Apr 15 10:30 .\ndrwxr-xr-x   5 user  staff    160 Apr 14 09:00 ..\ndrwxr-xr-x   3 user  staff     96 Apr 15 10:30 .git\ndrwxr-xr-x   4 user  staff    128 Apr 15 10:30 src\n-rw-r--r--   1 user  staff   1680 Apr 15 10:30 Cargo.toml\n-rw-r--r--   1 user  staff   3584 Apr 15 10:30 README.md\n";
    let out = compact_with(&c, input, "ls -la");
    assert!(out.contains("drwxr-xr-x"));
    assert!(!out.contains("total 48"));
    assert!(!out.contains(".git"));
    assert!(out.contains("Cargo.toml") && out.contains("README.md") && out.contains("src"));
}

#[test]
fn ls_match_noise_short_recursive() {
    let c = LsCompactor;
    let match_cases = [
        ("ls -la", true),
        ("ls -l", true),
        ("ls -lah /tmp", true),
        ("ls -R", true),
        ("ls", true),
        ("ls /tmp", true),
        ("ls -1", true),
        ("ls -1 packages", true),
        ("ls -F src", true),
        ("ls -d packages", false),
        ("ls --directory packages", false),
        ("ls -la | wc", false),
    ];
    for (cmd, want) in match_cases {
        assert_eq!(
            c.matches(
                "Bash",
                &json!({"command": cmd}).as_object().unwrap().clone()
            ),
            want,
            "cmd {}",
            cmd
        );
    }

    let mut b = String::new();
    b.push_str("total 0\n");
    b.push_str("drwxr-xr-x  2 user staff   64 Apr 15 10:30 src\n");
    b.push_str("drwxr-xr-x  2 user staff   64 Apr 15 10:30 node_modules\n");
    b.push_str("drwxr-xr-x  2 user staff   64 Apr 15 10:30 .git\n");
    b.push_str("drwxr-xr-x  2 user staff   64 Apr 15 10:30 dist\n");
    b.push_str("drwxr-xr-x  2 user staff   64 Apr 15 10:30 .next\n");
    b.push_str("-rw-r--r--  1 user staff 1000 Apr 15 10:30 package.json\n");
    b.push_str("-rw-r--r--  1 user staff    0 Apr 15 10:30 .DS_Store\n");
    for i in 0..20 {
        b.push_str(&format!(
            "-rw-r--r--  1 user staff {:4} Apr 15 10:30 real{:02}.txt\n",
            100 * (i + 1),
            i
        ));
    }
    let out = compact_with(&c, &b, "ls -la");
    for noise in ["node_modules", ".git", "dist", ".next", ".DS_Store"] {
        assert!(!out.contains(noise), "should filter {}: {}", noise, out);
    }
    assert!(out.contains("src/"));
    assert!(out.contains("package.json"));
    assert!(out.contains("21 files, 1 dirs"), "{}", out);

    let input = ".:\ntotal 0\ndrwxr-xr-x  2 user staff  64 Apr 15 10:30 src\ndrwxr-xr-x  2 user staff  64 Apr 15 10:30 node_modules\n\n./src:\ntotal 0\n-rw-r--r--  1 user staff 100 Apr 15 10:30 main.go\n\n./node_modules:\ntotal 0\n-rw-r--r--  1 user staff 999 Apr 15 10:30 huge_lib.js\n";
    let out = compact_with(&c, input, "ls -lR");
    assert!(!out.contains("huge_lib.js"));
    assert!(out.contains("main.go"));

    let input = "CLAUDE.md\nREADME.md\nnode_modules\n.git\nsrc\ndist\npackage.json\n.DS_Store\n";
    let out = compact_with(&c, input, "ls");
    let listing = out.split("\nhidden (").next().unwrap_or(&out);
    for noise in ["node_modules", ".git", "dist", ".DS_Store"] {
        assert!(
            !listing.contains(noise),
            "listing should not contain {}: {}",
            noise,
            out
        );
    }
    assert!(out.contains("CLAUDE.md") && out.contains("src"));
    assert!(out.contains("hidden (4):"), "{}", out);

    let input = "main.go\nrun.sh*\nsrc/\nmodule.so@\nfifo|\n";
    let out = compact_with(&c, input, "ls -F");
    assert!(!out.contains("run.sh*") && !out.contains("module.so@") && !out.contains("fifo|"));
    assert!(out.contains("src/"));

    let input = "main.go\nREADME.md\nsrc\n";
    assert_eq!(compact_with(&c, input, "ls"), input);

    let mut b = String::new();
    for i in 0..105 {
        b.push_str(&format!("file{:03}.txt\n", i));
    }
    let out = compact_with(&c, &b, "ls -1");
    assert!(out.contains("...+25 more entries"), "{}", out);

    let input = "main.go   README.md   src   tests   docs\nfoo.go    bar.go      baz.go\n";
    assert_eq!(compact_with(&c, input, "ls"), input);
}

#[test]
fn grep_tests() {
    let c = GrepCompactor;
    let input = "packages/excalidraw/src/core/config.rs:12:pub struct Config {\npackages/excalidraw/src/core/config.rs:45:impl Config { /* primary impl block */\npackages/excalidraw/src/core/config.rs:89:fn load_config() -> Config { /* read from disk */\npackages/excalidraw/src/core/config.rs:112:pub fn config_path() -> PathBuf { default() }\npackages/excalidraw/src/core/config.rs:134:fn default_config() -> Config { Config::new() }\npackages/excalidraw/src/main.rs:8:use crate::core::config::Config;\npackages/excalidraw/src/main.rs:23:let config = Config::load()?;\n";
    let out = compact_with(&c, input, "grep -rn Config .");
    assert!(out.contains("7 matches in 2 files"), "{}", out);
    assert!(
        out.contains("packages/excalidraw/src/core/config.rs (5 matches):"),
        "{}",
        out
    );
    assert!(
        out.contains("packages/excalidraw/src/main.rs (2 matches):"),
        "{}",
        out
    );
    assert!(out.contains("12:"));
    assert!(!out.contains("[file]"));

    let input = "\x1b[35msrc/main.rs\x1b[0m:\x1b[32m10\x1b[0m:fn main() {\n";
    let out = compact_with(&c, input, "rg main .");
    assert!(!out.contains("\x1b"));

    assert!(c.matches(
        "Bash",
        &json!({"command": "grep -rn foo ."})
            .as_object()
            .unwrap()
            .clone()
    ));
    assert!(c.matches(
        "Bash",
        &json!({"command": "rg -n foo ."})
            .as_object()
            .unwrap()
            .clone()
    ));
    assert!(!c.matches(
        "Bash",
        &json!({"command": "git status"})
            .as_object()
            .unwrap()
            .clone()
    ));
    assert!(!c.matches(
        "Grep",
        &json!({"pattern": "foo"}).as_object().unwrap().clone()
    ));
    assert!(!c.matches(
        "Bash",
        &json!({"command": "find /Users/dev/proj -type f -name '*.ts' | xargs grep PATTERN"})
            .as_object()
            .unwrap()
            .clone()
    ));
    assert!(!c.matches(
        "Bash",
        &json!({"command": "find . | xargs -I {} grep PATTERN {}"})
            .as_object()
            .unwrap()
            .clone()
    ));

    let pat_cases = [
        ("grep -rn Config .", "Config"),
        ("rg -n 'foo bar' .", "foo bar"),
        ("grep -i -e pattern file", "pattern"),
        ("rg --type rust fn_name .", "fn_name"),
        ("grep -rn --include='*.go' main .", "main"),
    ];
    for (cmd, want) in pat_cases {
        assert_eq!(
            super::compact_grep::extract_grep_pattern(cmd),
            want,
            "cmd {}",
            cmd
        );
    }

    let mut b = String::new();
    for _ in 1..=60 {
        b.push_str("src/big.rs:000:match line\n");
    }
    let out = compact_with(&c, &b, "rg match .");
    assert!(out.contains("... +50 more"), "{}", out);

    let mut b = String::new();
    for i in 0..60 {
        for ln in 0..5 {
            b.push_str(&format!("packages/excalidraw/src/components/Widget{:02}/handler.tsx:{}:  return processMatchedValue(input, options);\n", i, 10 + ln));
        }
    }
    let out = compact_with(&c, &b, "grep -rn processMatched .");
    assert!(out.contains("hidden (10):"), "{}", out);
    assert!(out.contains("more matches in"), "{}", out);

    let input = "packages/excalidraw/src/core/canvas/runner.rs:    let ctx = canvas.getContext(\"2d\");\npackages/excalidraw/src/core/canvas/runner.rs:    ctx.fillRect(0, 0, 10, 10);\npackages/excalidraw/src/core/canvas/runner.rs:    let other_ctx = secondary_canvas.getContext(\"2d\");\npackages/excalidraw/src/core/canvas/runner.rs:    other_ctx.clearRect(0, 0, 10, 10);\npackages/excalidraw/src/core/render/pipeline.rs:    const ctx = this.canvas.getContext(\"2d\");\npackages/excalidraw/src/core/render/pipeline.rs:    const ctx2 = self.snapshot.getContext(\"2d\");\n";
    let out = compact_with(&c, input, "grep -r \"getContext\" /tmp/src");
    assert!(out.contains("6 matches in 2 files"), "{}", out);

    let input = "src/core/runner.rs\nsrc/core/config.rs\nsrc/render.rs\ntests/foo.rs\n";
    let out = compact_with(&c, input, "grep -rl \"pattern\" /tmp/src");
    assert!(out.contains("4 files"), "{}", out);

    let input = "packages/excalidraw/src/core/runner.rs-9-fn before_match_setup() {\npackages/excalidraw/src/core/runner.rs-10-    let prep = something();\npackages/excalidraw/src/core/runner.rs:11:    let ctx = canvas.getContext(\"2d\");\npackages/excalidraw/src/core/runner.rs-12-    use_ctx(ctx);\npackages/excalidraw/src/core/runner.rs-13-}\npackages/excalidraw/src/core/runner.rs:42:    ctx.fillRect(0, 0, 10, 10);\npackages/excalidraw/src/core/runner.rs-43-    finalize();\n";
    let out = compact_with(
        &c,
        input,
        "grep -nC 2 \"ctx\" packages/excalidraw/src/core/runner.rs",
    );
    assert!(out.contains("(2 matches)"), "{}", out);
    assert!(
        out.contains("before_match_setup") && out.contains("finalize()"),
        "{}",
        out
    );
    assert!(
        out.contains("    9-") || out.contains("9- fn before_match_setup"),
        "{}",
        out
    );
    assert!(out.contains("  11: "), "{}", out);

    let input = "a.go:1:x\na.go:2:y\n";
    let out = compact_with(&c, input, "grep -n x a.go");
    assert_eq!(out, input);

    let input = "12:    let response = fetch().await?;\n45:    stream.next().await;\n89:    body.parse::<Foo>()?;\n";
    let out = compact_with(&c, input, "grep -n \"response|stream|body\" /tmp/a.rs");
    assert!(out.contains("3 matches"), "{}", out);
}

#[test]
fn find_tests() {
    let c = FindCompactor;
    let input = "./packages/excalidraw/src/core/config.rs\n./packages/excalidraw/src/core/runner.rs\n./packages/excalidraw/src/core/utils.rs\n./packages/excalidraw/src/cmds/git.rs\n./packages/excalidraw/src/cmds/grep_cmd.rs\n./packages/excalidraw/src/cmds/ls.rs\n./packages/excalidraw/src/main.rs\n./packages/excalidraw/tests/test_config.rs\n./packages/excalidraw/tests/test_runner.rs\n";
    let out = compact_with(&c, input, "find . -name '*.rs'");
    assert!(!out.contains("./"));
    assert!(out.contains("9 files"), "{}", out);
    assert!(out.contains("src/"), "{}", out);
    assert!(out.contains("core/ (3 files)"), "{}", out);
    assert!(out.contains("    - config.rs"), "{}", out);

    let input = "/Users/foo/Projects/workspace-index/packages/excalidraw/src/components/Widget/a.go\n/Users/foo/Projects/workspace-index/packages/excalidraw/src/components/Widget/b.go\n/Users/foo/Projects/workspace-index/packages/excalidraw/src/components/Widget/c.go\n/Users/foo/Projects/workspace-index/packages/excalidraw/src/components/Widget/d.go\n/Users/foo/Projects/workspace-index/packages/excalidraw/lib/handlers/server.go\n/Users/foo/Projects/workspace-index/packages/excalidraw/lib/handlers/client.go\n";
    let out = compact_with(&c, input, "find /Users/foo/project -name '*.go'");
    assert!(out.contains("root:"), "{}", out);
    assert!(!out.contains("/Users/foo/project/src/a.go"));

    let mut b = String::new();
    for i in 0..30 {
        b.push_str(&format!(
            "./packages/excalidraw/src/components/dir{:02}/Widget.tsx\n",
            i
        ));
    }
    let out = compact_with(&c, &b, "find . -name '*.tsx'");
    assert!(out.contains("+10 more dirs"), "{}", out);

    let mut b = String::new();
    for i in 0..25 {
        b.push_str(&format!("./src/file{:02}.rs\n", i));
    }
    let out = compact_with(&c, &b, "find . -name '*.rs'");
    assert!(out.contains("- ... +5 more"), "{}", out);
    assert!(!out.contains("(+5)"));
    assert!(out.contains("hidden (5)"), "{}", out);
    assert!(out.contains("file20.rs"), "{}", out);

    let mut b = String::new();
    let prefix = "./packages/excalidraw/src/components/widget";
    for i in 0..10 {
        b.push_str(&format!("{}/file{:02}.go\n", prefix, i));
        b.push_str(&format!("{}/file{:02}.ts\n", prefix, i));
        b.push_str(&format!("{}/file{:02}.rs\n", prefix, i));
    }
    let out = compact_with(&c, &b, "find . -name '*'");
    assert!(out.contains("ext:"), "{}", out);

    let out = compact_with(
        &c,
        "./src/a.go\n./src/b.go\n./lib/c.go\n",
        "find . -name '*.go'",
    );
    assert!(!out.contains("ext:"), "{}", out);

    let input = "./AGENTS.md\n./README.md\n";
    assert_eq!(
        compact_with(
            &c,
            input,
            "find . -maxdepth 2 -name 'AGENTS.md' -o -name 'README.md'"
        ),
        input
    );
}

#[test]
fn large_inputs_are_bounded() {
    let mut sb = String::new();
    for i in 0..10_000 {
        sb.push_str(&format!("abc{:07} feat: change {}\n", i, i));
    }
    let out = GitLogCompactor
        .compact(&sb, &bash_ctx("git log --oneline"))
        .unwrap();
    assert_eq!(out.trim().split('\n').count(), 21);
    assert_eq!(
        out.trim().split('\n').next_back().unwrap(),
        "... +9980 more commits"
    );

    let mut sb = String::new();
    for i in 0..10_000 {
        sb.push_str(&format!("abc{:07} HEAD@{{{}}}: commit: msg {}\n", i, i, i));
    }
    let out = GitReflogCompactor
        .compact(&sb, &bash_ctx("git reflog"))
        .unwrap();
    assert_eq!(out.trim().split('\n').count(), 21);

    let mut sb = String::new();
    for i in 0..10_000 {
        sb.push_str(&format!(
            "stash@{{{}}}: WIP on main: abc{:07} subject {}\n",
            i, i, i
        ));
    }
    let out = GitStashCompactor.compact(&sb, &Context::default()).unwrap();
    assert_eq!(out.trim().split('\n').count(), 21);

    let mut sb = String::new();
    sb.push_str("* main                abc1234 [origin/main] latest\n");
    for i in 0..10_000 {
        sb.push_str(&format!("  branch/{:07}    abc{:07} subject {}\n", i, i, i));
    }
    let out = GitBranchCompactor
        .compact(&sb, &Context::default())
        .unwrap();
    assert_eq!(out.trim().split('\n').count(), 21);

    let mut sb = String::new();
    for f in 0..500 {
        for m in 0..20 {
            sb.push_str(&format!(
                "src/pkg{:03}/file.go:{}:match text for {}\n",
                f,
                m + 1,
                m
            ));
        }
    }
    let out = compact_with(&GrepCompactor, &sb, "grep -rn match .");
    assert!(
        out.len() < sb.len() / 10,
        "raw={} out={}",
        sb.len(),
        out.len()
    );

    let mut sb = String::new();
    for d in 0..100 {
        for f in 0..100 {
            sb.push_str(&format!("./src/pkg{:03}/file{:03}.go\n", d, f));
        }
    }
    let out = compact_with(&FindCompactor, &sb, "find . -name '*.go'");
    assert!(
        out.len() < sb.len() / 2,
        "raw={} out={}",
        sb.len(),
        out.len()
    );

    let mut sb = String::from(".\n");
    for i in 0..10_000 {
        sb.push_str(&format!("\u{251c}\u{2500}\u{2500} file{:05}.txt\n", i));
    }
    let out = TreeCompactor.compact(&sb, &Context::default()).unwrap();
    assert!(out.matches('\n').count() <= 202);
    assert!(out.contains("... +"));
}

fn registry_at(level: i64) -> Registry {
    Registry::default_registry().with_level(CompressionLevel::parse_i64(level).unwrap())
}

fn compact_at(level: i64, cmd: &str, raw: &str) -> crate::compact::CompactResult {
    registry_at(level).compact(
        "Bash",
        &json!({"command": cmd}).as_object().unwrap().clone(),
        raw,
    )
}

fn find_ext_listing(counts: &[(&str, usize)]) -> String {
    let mut b = String::new();
    for (ext, n) in counts {
        for i in 0..*n {
            b.push_str(&format!("./src/file{:02}{}\n", i, ext));
        }
    }
    b
}

#[test]
fn find_tied_extensions_sort_by_name() {
    let input = find_ext_listing(&[(".go", 12), (".rs", 12), (".ts", 12)]);
    let out = compact_with(&FindCompactor, &input, "find . -type f");
    assert!(out.contains("\next: .go(12) .rs(12) .ts(12)\n"), "{}", out);
}

#[test]
fn find_level_four_keeps_two_tied_extensions() {
    let input = find_ext_listing(&[(".go", 12), (".rs", 12), (".ts", 12)]);
    let res = compact_at(4, "find . -type f", &input);
    assert_eq!(res.compactor_name, "find");
    assert!(
        res.output.contains("\next: .go(12) .rs(12)\n"),
        "{}",
        res.output
    );
    assert!(!res.output.contains(".ts("), "{}", res.output);
}

#[test]
fn find_extensions_sort_by_count_then_name() {
    let input = find_ext_listing(&[(".ts", 20), (".go", 12)]);
    let out = compact_with(&FindCompactor, &input, "find . -type f");
    assert!(out.contains("\next: .ts(20) .go(12)\n"), "{}", out);
}

#[test]
fn find_compaction_is_byte_stable() {
    let input = find_ext_listing(&[(".go", 12), (".rs", 12), (".ts", 12)]);
    let first = compact_with(&FindCompactor, &input, "find . -type f");
    let second = compact_with(&FindCompactor, &input, "find . -type f");
    assert_eq!(first, second);
    assert!(
        first.contains("\next: .go(12) .rs(12) .ts(12)\n"),
        "{}",
        first
    );
}

#[test]
fn find_single_extension_omits_ext_line() {
    let input = find_ext_listing(&[(".go", 12)]);
    let out = compact_with(&FindCompactor, &input, "find . -name '*.go'");
    assert!(!out.contains("ext:"), "{}", out);
}

#[test]
fn registry_command_coverage_matches() {
    let raw = "[INFO] Building app 1.0\n[INFO] BUILD SUCCESS\n[WARNING] deprecated\n";
    let cases = [
        ("mvn -q test", "mvn"),
        ("./mvnw package", "mvn"),
        ("mvnw.cmd verify", "mvn"),
        ("mvnd verify", "mvnd"),
        ("mvnd.cmd test", "mvnd"),
        ("rtk mvn test", "passthrough"),
        ("rtk mvnd test", "passthrough"),
        ("gradlew test", "gradle"),
        ("./gradlew build", "gradle"),
        ("rtk gradlew test", "passthrough"),
        ("cargo test", "cargo"),
        ("rtk cargo test", "passthrough"),
        ("python -m pytest", "pytest"),
        ("python3 -m pytest", "pytest"),
        ("uv run pytest", "pytest"),
        ("pytest -q", "pytest"),
        ("npm run build", "js_build"),
        ("vite build", "js_build"),
        ("golangci-lint run", "lint"),
        ("docker build -t app .", "docker"),
        ("tail -n 200 app.log", "log_tail"),
        ("git log --stat", "git_log"),
        ("git log -p", "git_log"),
        ("echo start; mvn test", "passthrough"),
        ("cat pom.xml", "passthrough"),
        ("sed -n '1,80p' src/main/java/App.java", "passthrough"),
        ("tail -n 40 src/main.rs", "passthrough"),
    ];
    for (cmd, want) in cases {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, want, "cmd {}", cmd);
        assert!(res.output.len() <= raw.len(), "cmd {}", cmd);
    }
}

#[test]
fn rtk_commands_pass_through_without_recompaction() {
    let long_file: String = (0..120)
        .map(|i| format!("fn line_{}() {{}}\n", i))
        .collect();
    let git_status = compound_git_status();
    let ls = compound_ls();

    for level in [2, 4] {
        for cmd in [
            "rtk read src/main.rs",
            "FOO=1 rtk read src/main.rs",
            "cd /repo && rtk read src/main.rs",
            "/usr/bin/rtk read src/main.rs",
        ] {
            let res = compact_at(level, cmd, &long_file);
            assert_eq!(
                res.compactor_name, "passthrough",
                "level {} cmd {}",
                level, cmd
            );
            assert_eq!(res.output, long_file, "level {} cmd {}", level, cmd);
            assert!(!res.changed, "level {} cmd {}", level, cmd);
        }
        for (cmd, raw) in [
            ("rtk ls -la", ls.as_str()),
            ("rtk git status", git_status.as_str()),
            ("rtk git diff", "diff --git a/x b/x\n+new line\n"),
        ] {
            let res = compact_at(level, cmd, raw);
            assert_eq!(
                res.compactor_name, "passthrough",
                "level {} cmd {}",
                level, cmd
            );
            assert_eq!(res.output, raw, "level {} cmd {}", level, cmd);
        }
        let raw = format!("{}---\n{}", git_status, long_file);
        let res = compact_at(level, "git status; echo ---; rtk read src/main.rs", &raw);
        assert_eq!(res.compactor_name, "passthrough", "level {}", level);
        assert_eq!(res.output, raw, "level {}", level);
    }

    let input = json!({"command": "rtk read src/main.rs"})
        .as_object()
        .unwrap()
        .clone();
    assert!(crate::compact::level::protects_file_body("Bash", &input));
}

#[test]
fn maven_success_and_failure_content() {
    let success = concat!(
        "[INFO] Scanning for projects...\n",
        "Downloading from central: https://repo.example/org/apache/maven/plugins/maven-surefire-plugin.pom\n",
        "Progress (1): 1.2 kB\n",
        "[INFO] --- maven-resources-plugin:3.3.1:resources (default-resources) @ app ---\n",
        "[INFO] --- maven-surefire-plugin:3.2.5:test (default-test) @ app ---\n",
        "[INFO] Running com.example.AppTest\n",
        "[INFO] Tests run: 5, Failures: 0, Errors: 0, Skipped: 0, Time elapsed: 0.12 s - in com.example.AppTest\n",
        "[INFO] Running com.example.ServiceTest\n",
        "[INFO] Tests run: 7, Failures: 0, Errors: 0, Skipped: 0, Time elapsed: 0.08 s - in com.example.ServiceTest\n",
        "[INFO] Tests run: 12, Failures: 0, Errors: 0, Skipped: 0\n",
        "[INFO] BUILD SUCCESS\n",
        "[INFO] Total time:  3.412 s\n",
    );
    let res = compact_at(2, "mvn test", success);
    assert_eq!(res.compactor_name, "mvn");
    assert!(!res.output.contains("Downloading from "), "{}", res.output);
    assert!(!res.output.contains("--- maven"), "{}", res.output);
    assert!(
        !res.output.contains("com.example.AppTest"),
        "{}",
        res.output
    );
    assert!(res.output.contains("Tests run: 12"), "{}", res.output);
    assert!(res.output.contains("BUILD SUCCESS"), "{}", res.output);
    assert!(
        res.output.contains("... collapsed 2 passing test classes"),
        "{}",
        res.output
    );
    assert!(res.output.len() <= success.len());

    let failure = concat!(
        "[INFO] Running com.example.BrokenTest\n",
        "[ERROR] Tests run: 3, Failures: 1, Errors: 0, Skipped: 0, Time elapsed: 0.10 s - in com.example.BrokenTest\n",
        "[ERROR] com.example.BrokenTest.testAdd:42 expected: <2> but was: <3>\n",
        "[ERROR] Tests run: 3, Failures: 1, Errors: 0, Skipped: 0\n",
        "[ERROR] Failed to execute goal org.apache.maven.plugins:maven-surefire-plugin:3.2.5:test on project app\n",
        "[INFO] BUILD FAILURE\n",
    );
    let res = compact_at(2, "mvn test", failure);
    assert_eq!(res.compactor_name, "mvn");
    for want in [
        "com.example.BrokenTest",
        "Failures: 1",
        "expected: <2> but was: <3>",
        "[ERROR]",
        "BUILD FAILURE",
    ] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(res.output.len() <= failure.len());
}

#[test]
fn maven_multimodule_and_mvnd_parallel_failures() {
    let multi = concat!(
        "[INFO] Building module-a 1.0\n",
        "[INFO] --- maven-surefire-plugin:3.2.5:test @ module-a ---\n",
        "[INFO] Tests run: 4, Failures: 0, Errors: 0, Skipped: 0 - in com.example.ATest\n",
        "[INFO] Building module-b 1.0\n",
        "[INFO] Running com.example.BTest\n",
        "[ERROR] Tests run: 2, Failures: 1, Errors: 0, Skipped: 0 - in com.example.BTest\n",
        "[ERROR] Failed to execute goal org.apache.maven.plugins:maven-surefire-plugin:3.2.5:test on project module-b\n",
        "[INFO] Reactor Summary for parent 1.0:\n",
        "[INFO] module-a ............................................ SUCCESS [  1.2 s]\n",
        "[INFO] module-b ............................................ FAILURE [  0.9 s]\n",
        "[INFO] BUILD FAILURE\n",
    );
    let res = compact_at(2, "mvn test", multi);
    assert_eq!(res.compactor_name, "mvn");
    for want in [
        "Reactor Summary",
        "module-a",
        "module-b",
        "FAILURE",
        "BUILD FAILURE",
        "Failed to execute goal",
    ] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(res.output.len() <= multi.len());

    let parallel = concat!(
        "[module-a] [INFO] Building module-a 1.0\n",
        "[module-b] [INFO] Building module-b 1.0\n",
        "[module-a] [INFO] Tests run: 4, Failures: 0, Errors: 0, Skipped: 0 - in com.example.ATest\n",
        "[module-b] [ERROR] Tests run: 2, Failures: 1, Errors: 0, Skipped: 0 - in com.example.BTest\n",
        "[module-b] [ERROR] Failed to execute goal on project module-b\n",
        "[module-b] [INFO] BUILD FAILURE\n",
    );
    let res = compact_at(2, "mvnd test", parallel);
    assert_eq!(res.compactor_name, "mvnd");
    for want in [
        "[module-b]",
        "com.example.BTest",
        "[ERROR]",
        "BUILD FAILURE",
    ] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(
        res.output.contains("... collapsed 1 passing test classes"),
        "{}",
        res.output
    );
    assert!(
        !res.output.contains("more failing classes"),
        "{}",
        res.output
    );
    assert!(res.output.len() <= parallel.len());
}

#[test]
fn maven_quiet_failure_and_debug_passthrough() {
    let quiet = concat!(
        "[ERROR] Failed to execute goal org.apache.maven.plugins:maven-compiler-plugin:3.11.0:compile\n",
        "[ERROR] /src/main/java/App.java:[12,9] cannot find symbol\n",
        "[ERROR] To see the full stack trace of the errors, re-run Maven with the -e switch.\n",
        "[ERROR] Re-run Maven using the -X switch to enable full debug logging.\n",
    );
    let res = compact_at(2, "mvn -q test", quiet);
    assert_eq!(res.compactor_name, "mvn");
    assert!(res.output.contains("[ERROR]"), "{}", res.output);
    assert!(
        res.output.contains("Failed to execute goal"),
        "{}",
        res.output
    );
    assert!(res.output.contains("App.java:[12,9]"), "{}", res.output);
    assert!(
        !res.output.contains("To see the full stack trace"),
        "{}",
        res.output
    );
    assert!(res.output.len() <= quiet.len());

    let debug = "[INFO] Debugging enabled\n[DEBUG] classpath=...\n[INFO] BUILD SUCCESS\n";
    let res = compact_at(2, "mvn -X test", debug);
    assert_eq!(res.compactor_name, "mvn");
    assert_eq!(res.output, debug);
    assert!(!res.changed);
}

#[test]
fn js_build_and_docker_build_diagnostics() {
    let build = concat!(
        "vite v5.0.0 building for production...\n",
        "transforming (1) src/main.ts...\n",
        "transforming (2) src/app.ts...\n",
        "warning: deprecated API used in src/app.ts\n",
        "src/app.ts:10:5 - error TS2304: Cannot find name 'foo'\n",
        "✓ 42 modules transformed.\n",
        "dist/assets/index.js  120.00 kB\n",
        "✓ built in 1.20s\n",
    );
    for cmd in ["npm run build", "vite build"] {
        let res = compact_at(2, cmd, build);
        assert_eq!(res.compactor_name, "js_build", "cmd {}", cmd);
        for want in [
            "warning: deprecated",
            "error TS2304",
            "dist/assets/index.js",
            "built in",
        ] {
            assert!(res.output.contains(want), "cmd {} missing {}", cmd, want);
        }
        assert!(!res.output.contains("transforming (1)"), "cmd {}", cmd);
        assert!(res.output.len() <= build.len(), "cmd {}", cmd);
    }

    let docker_fail = concat!(
        "#1 [internal] load build definition from Dockerfile\n",
        "#1 DONE 0.0s\n",
        "#4 [2/4] RUN npm run build\n",
        "#4 0.1234 npm ERR! error TS2304: Cannot find name 'foo'\n",
        "#4 ERROR: process \"/bin/sh -c npm run build\" did not complete successfully: exit code: 1\n",
    );
    let res = compact_at(2, "docker build -t app .", docker_fail);
    assert_eq!(res.compactor_name, "docker");
    for want in ["ERROR: process", "/bin/sh -c npm run build", "TS2304"] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(!res.output.contains("#1 DONE"), "{}", res.output);
    assert!(res.output.len() <= docker_fail.len());
}

#[test]
fn git_log_full_and_patch_intent() {
    let mut full = String::new();
    for i in 0..35 {
        full.push_str(&format!(
            "commit abc{:05}\nAuthor: Alice <alice@example.com>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\n    feat: change {}\n\n",
            i, i
        ));
    }
    let res = compact_at(2, "git log -n 30", &full);
    assert_eq!(res.compactor_name, "git_log");
    let lines: Vec<&str> = res.output.trim().split('\n').collect();
    assert_eq!(lines.len(), 31, "{}", res.output);
    assert!(
        lines[0].contains("abc00000")
            && lines[0].contains("Alice")
            && lines[0].contains("feat: change 0")
    );
    assert!(lines[29].contains("abc00029") && lines[29].contains("feat: change 29"));
    assert_eq!(lines[30], "... +5 more commits");
    assert!(!res.output.contains("Date:"));
    assert!(res.output.len() <= full.len());

    let stat = concat!(
        "commit abc1234567890\n",
        "Author: Alice <alice@example.com>\n",
        "Date:   Mon Jan 1 00:00:00 2024 +0000\n",
        "\n",
        "    fix: adjust parser\n",
        "\n",
        " src/app.rs | 2 +-\n",
        " 1 file changed, 1 insertion(+), 1 deletion(-)\n",
        "\n",
    );
    let res = compact_at(2, "git log --stat", stat);
    assert_eq!(res.compactor_name, "git_log");
    for want in [
        "commit abc1234567890",
        "src/app.rs | 2 +-",
        "1 file changed, 1 insertion(+), 1 deletion(-)",
    ] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(!res.output.contains("diff --git"), "{}", res.output);
    assert!(res.output.len() <= stat.len());

    let diff = concat!(
        "commit abc1234\nAuthor: Alice <alice@example.com>\n\n    feat: ship\n\n",
        "diff --git a/src/app.rs b/src/app.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/src/app.rs\n",
        "+++ b/src/app.rs\n",
        "@@ -1 +1 @@\n",
        "-old\n",
        "+new\n",
    );
    for cmd in ["git log -p", "git log --patch"] {
        let res = compact_at(2, cmd, diff);
        assert_eq!(res.compactor_name, "git_log", "cmd {}", cmd);
        assert!(
            !res.output.contains("diff --git"),
            "cmd {} {}",
            cmd,
            res.output
        );
        assert!(!res.output.contains("index 1111111"), "cmd {}", cmd);
        assert!(res.output.contains("--- a/src/app.rs"), "cmd {}", cmd);
        assert!(res.output.contains("+new"), "cmd {}", cmd);
        assert!(res.output.len() <= diff.len(), "cmd {}", cmd);
    }
}

#[test]
fn compression_level_behavior() {
    assert_eq!(CompressionLevel::DEFAULT.get(), 2);
    assert_eq!(registry_at(2).level().get(), 2);

    let mut oneline = String::new();
    for i in 0..50 {
        oneline.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    let at2 = compact_at(2, "git log --oneline", &oneline);
    assert_eq!(at2.output.trim().split('\n').count(), 21);
    assert!(at2.output.contains("... +30 more commits"));

    let status = "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add\" to stage)\n\tmodified:   foo.go\n";
    let unknown = "line one\nline two\n";
    for cmd in ["git status", "echo hello"] {
        let raw = if cmd == "git status" { status } else { unknown };
        let res = compact_at(0, cmd, raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }

    let at1 = compact_at(1, "git log --oneline", &oneline);
    let at1_lines = at1.output.trim().split('\n').count();
    assert_eq!(at1_lines, 41);
    assert!(at1.output.contains("... +10 more commits"));
    assert!(at1_lines > at2.output.trim().split('\n').count());

    let at3 = compact_at(3, "git log --oneline", &oneline);
    let at3_lines = at3.output.trim().split('\n').count();
    assert_eq!(at3_lines, 11);
    assert!(at3.output.contains("... +40 more commits"));
    assert!(at3_lines < at2.output.trim().split('\n').count());

    let messy = "\x1b[31mprogress 50%\x1b[0m\nprogress 50%\nprogress 50%\nSTATUS ok\nSTATUS ok\n";
    let res = compact_at(3, "echo noisy", messy);
    assert_eq!(res.compactor_name, "normalize", "{}", res.output);
    assert!(!res.output.contains("\x1b["), "{}", res.output);
    assert_eq!(
        res.output.matches("progress 50%").count(),
        1,
        "{}",
        res.output
    );
    assert_eq!(res.output.matches("STATUS ok").count(), 1, "{}", res.output);

    let mut long_log = String::new();
    for i in 0..120 {
        if i == 5 || i == 115 {
            long_log.push_str(&format!("ERROR: step {} failed\n", i));
        } else {
            long_log.push_str(&format!("info: log line {}\n", i));
        }
    }
    let res = compact_at(4, "echo long", &long_log);
    assert_eq!(res.compactor_name, "truncate", "{}", res.output);
    assert!(
        res.output.contains("... omitted 90 lines ..."),
        "{}",
        res.output
    );
    assert!(res.output.starts_with("info: log line 0\n"));
    assert!(res.output.contains("ERROR: step 5 failed"));
    assert!(res.output.contains("ERROR: step 115 failed"));
    assert!(res.output.trim_end().ends_with("info: log line 119"));
    assert!(res.output.len() <= long_log.len());

    for cmd in [
        "cat /tmp/app.log",
        "sed -n '1,80p' /tmp/app.log",
        "nl -ba /tmp/app.log",
        "tail -n 40 src/main.rs",
    ] {
        let res = compact_at(4, cmd, &long_log);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, long_log, "cmd {}", cmd);
    }
}

#[test]
fn safety_never_expands_and_compound_passthrough() {
    let mut oneline50 = String::new();
    for i in 0..50 {
        oneline50.push_str(&format!("abc{:05} feat: change {}\n", i, i));
    }
    let mut ls100 = String::new();
    for i in 0..100 {
        ls100.push_str(&format!(
            "-rw-r--r-- 1 u g 100 Apr 1 10:00 file{:03}.txt\n",
            i
        ));
    }
    let mut tree300 = String::from(".\n");
    for i in 0..300 {
        tree300.push_str(&format!("\u{251c}\u{2500}\u{2500} file{}.txt\n", i));
    }
    let cases = [
        ("git log --oneline -n 50", oneline50.as_str()),
        ("ls -la", ls100.as_str()),
        ("grep -rn foo .", ls100.as_str()),
        ("find . -name '*.go'", ls100.as_str()),
        ("tree", tree300.as_str()),
        (
            "mvn test",
            "[ERROR] Failed to execute goal\n[INFO] BUILD FAILURE\n",
        ),
        (
            "mvnd test",
            "[module-b] [ERROR] Tests run: 1, Failures: 1\n",
        ),
        (
            "npm run build",
            "transforming...\nerror TS2304\n✓ built in 1s\n",
        ),
        ("docker build -t app .", "#4 ERROR: process failed\n"),
        ("echo unknown", "\x1b[31mhello\x1b[0m\nhello\n"),
    ];
    for level in 0..=4 {
        for (cmd, raw) in cases {
            let res = compact_at(level, cmd, raw);
            assert!(
                res.output.len() <= raw.len(),
                "level {} cmd {} raw {} out {}",
                level,
                cmd,
                raw.len(),
                res.output.len()
            );
            if level == 0 {
                assert_eq!(res.output, raw, "level 0 cmd {}", cmd);
            }
        }
    }

    let compound_raw = format!(
        "USER PID %CPU COMMAND\n{}",
        "root 1 0.0 /usr/bin/node\n".repeat(100)
    );
    let res = compact_at(2, "ps aux; echo ---; ls -la", &compound_raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, compound_raw);
    assert_eq!(res.output.lines().count(), 101);
}

#[test]
fn git_log_stat_keeps_real_stat_summary() {
    let stat = concat!(
        "commit abc1234567890\n",
        "Author: Alice <alice@example.com>\n",
        "Date:   Mon Jan 1 00:00:00 2024 +0000\n",
        "\n",
        "    fix: adjust parser\n",
        "\n",
        " src/app.rs | 2 +-\n",
        " 1 file changed, 1 insertion(+), 1 deletion(-)\n",
        "\n",
    );
    let res = compact_at(2, "git log --stat -n 1", stat);
    assert_eq!(res.compactor_name, "git_log");
    for want in [
        "commit abc1234567890",
        "src/app.rs | 2 +-",
        "1 file changed",
    ] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(!res.output.contains("diff --git"), "{}", res.output);
    assert!(
        !res.output
            .lines()
            .any(|l| l.contains("abc1234567890") && l.contains("Alice")),
        "collapsed into single-line list: {}",
        res.output
    );
    assert!(res.output.len() <= stat.len());
}

#[test]
fn maven_assertion_and_failing_class_cap() {
    let mut many = String::from("[INFO] Running com.example.ManyFailuresTest\n");
    for i in 0..25 {
        many.push_str(&format!(
            "[ERROR] Tests run: 1, Failures: 1, Errors: 0, Skipped: 0 - in com.example.Fail{}Test\n",
            i
        ));
    }
    many.push_str("[ERROR] Tests run: 25, Failures: 25, Errors: 0, Skipped: 0\n");
    many.push_str("[INFO] BUILD FAILURE\n");
    let res = compact_at(2, "mvn test", &many);
    assert_eq!(res.compactor_name, "mvn");
    assert!(
        res.output.contains("com.example.Fail0Test"),
        "{}",
        res.output
    );
    assert!(
        res.output.contains("... +5 more failing classes"),
        "{}",
        res.output
    );
    assert!(res.output.contains("BUILD FAILURE"), "{}", res.output);
    assert!(res.output.len() <= many.len());
}

#[test]
fn maven_diagnostic_goals_passthrough() {
    let raw = concat!(
        "[INFO] Scanning for projects...\n",
        "[INFO] --- maven-help-plugin:3.4.0:evaluate (default-cli) @ app ---\n",
        "[ERROR] Failed to execute goal\n",
    );
    for cmd in [
        "mvn help:evaluate -Dexpression=project.version",
        "mvn dependency:tree",
    ] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "mvn", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
}

#[test]
fn cargo_pytest_gradle_compactors_keep_diagnostics() {
    let cargo = concat!(
        "   Compiling app v0.1.0 (/src/app)\n",
        "    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.50s\n",
        "     Running unittests src/lib.rs (target/debug/deps/app-1234)\n",
        "\n",
        "running 3 tests\n",
        "test foo ... ok\n",
        "test bar ... ok\n",
        "test baz ... FAILED\n",
        "\n",
        "failures:\n",
        "\n",
        "---- baz stdout ----\n",
        "thread 'baz' panicked at src/lib.rs:10:5:\n",
        "assertion `left == right` failed\n",
        "\n",
        "failures:\n",
        "    baz\n",
        "\n",
        "test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
    );
    let res = compact_at(2, "cargo test", cargo);
    assert_eq!(res.compactor_name, "cargo");
    assert!(!res.output.contains("test foo ... ok"), "{}", res.output);
    assert!(
        res.output.contains("---- baz stdout ----"),
        "{}",
        res.output
    );
    assert!(res.output.contains("test result: FAILED"), "{}", res.output);
    assert!(res.output.len() <= cargo.len());

    let pytest = concat!(
        "============================= test session starts ==============================\n",
        "collected 3 items\n",
        "\n",
        "tests/test_app.py::test_ok PASSED                                        [ 33%]\n",
        "tests/test_app.py::test_other PASSED                                     [ 66%]\n",
        "tests/test_app.py::test_broken FAILED                                    [100%]\n",
        "\n",
        "=================================== FAILURES ===================================\n",
        "________________________________ test_broken _________________________________\n",
        "\n",
        "    def test_broken():\n",
        ">       assert 2 == 3\n",
        "E       assert 2 == 3\n",
        "\n",
        "tests/test_app.py:9: AssertionError\n",
        "=========================== short test summary info ============================\n",
        "FAILED tests/test_app.py::test_broken - assert 2 == 3\n",
        "========================= 1 failed, 2 passed in 0.12s ==========================\n",
    );
    let res = compact_at(2, "python -m pytest", pytest);
    assert_eq!(res.compactor_name, "pytest");
    assert!(!res.output.contains("PASSED"), "{}", res.output);
    assert!(res.output.contains("FAILURES"), "{}", res.output);
    assert!(res.output.contains("test_broken"), "{}", res.output);
    assert!(res.output.contains("1 failed, 2 passed"), "{}", res.output);
    assert!(res.output.len() <= pytest.len());

    let gradle = concat!(
        "Starting a Gradle Daemon (subsequent builds will be faster)\n",
        "> Configure project :app\n",
        "> Task :app:compileJava\n",
        "> Task :app:compileTestJava\n",
        "> Task :app:test FAILED\n",
        "\n",
        "FAILURE: Build failed with an exception.\n",
        "\n",
        "* What went wrong:\n",
        "Execution failed for task ':app:test'.\n",
        "\n",
        "BUILD FAILED in 3s\n",
    );
    let res = compact_at(2, "./gradlew test", gradle);
    assert_eq!(res.compactor_name, "gradle");
    assert!(
        !res.output.contains("> Task :app:compileJava"),
        "{}",
        res.output
    );
    assert!(
        !res.output.contains("Starting a Gradle Daemon"),
        "{}",
        res.output
    );
    for want in [
        "FAILURE:",
        "What went wrong",
        "Execution failed for task",
        "BUILD FAILED",
    ] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(res.output.len() <= gradle.len());
}

#[test]
fn git_status_short_branch_flags_passthrough_unchanged() {
    let raw = concat!(
        "## main...origin/main\n",
        " M src/compact/compact_git_status.rs\n",
        "?? docs/testing/2026-12-26-pending-status-and-exitfirst.md\n",
    );
    for cmd in ["git status -sb", "git status -bs"] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
        assert!(
            !res.output.contains("nothing to commit"),
            "cmd {} rewrote short status: {}",
            cmd,
            res.output
        );
    }
}

#[test]
fn git_status_nul_separated_short_format_passthrough_unchanged() {
    let raw = " M src/compact/compact_git_status.rs\0?? docs/testing/pending.md\0";
    let c = GitStatusCompactor;
    assert!(
        !c.matches(
            "Bash",
            &json!({"command": "git status -z"})
                .as_object()
                .unwrap()
                .clone()
        ),
        "git status -z should not match git_status"
    );
    let res = compact_at(2, "git status -z", raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
    assert!(!res.changed);
    assert!(
        !res.output.contains("nothing to commit"),
        "rewrote nul-separated status: {}",
        res.output
    );
}

#[test]
fn git_status_verbose_keeps_attached_diff_unchanged() {
    let raw = concat!(
        "On branch main\n",
        "Changes not staged for commit:\n",
        "  (use \"git add <file>...\" to update what will be committed)\n",
        "\tmodified:   a.txt\n",
        "\n",
        "diff --git a/a.txt b/a.txt\n",
        "index 5626abf..2bdf67a 100644\n",
        "--- a/a.txt\n",
        "+++ b/a.txt\n",
        "@@ -1 +1 @@\n",
        "-one\n",
        "+two\n",
    );
    let c = GitStatusCompactor;
    for cmd in ["git status -v", "git status -vv", "git status --verbose"] {
        assert!(
            !c.matches(
                "Bash",
                &json!({"command": cmd}).as_object().unwrap().clone()
            ),
            "cmd {}",
            cmd
        );
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
        assert!(
            res.output.contains("diff --git a/a.txt b/a.txt"),
            "cmd {}",
            cmd
        );
        assert!(res.output.contains("@@ -1 +1 @@"), "cmd {}", cmd);
        assert!(
            !res.output.contains("\tdiff --git"),
            "cmd {} turned diff into a fake file list: {}",
            cmd,
            res.output
        );
    }
}

#[test]
fn git_status_raw_listings_stay_intact_at_level_four() {
    let mut short = String::from("## main...origin/main\n");
    for i in 0..50 {
        short.push_str(&format!(" M src/file{:02}.rs\n", i));
    }
    let middle = "src/file25.rs";
    assert!(short.contains(middle));

    let mut nul = String::new();
    for i in 0..50 {
        nul.push_str(&format!(" M src/file{:02}.rs\0", i));
    }

    let mut verbose = String::from(
        "On branch main\nChanges not staged for commit:\n\tmodified:   src/file25.rs\n\n",
    );
    verbose.push_str("diff --git a/src/file25.rs b/src/file25.rs\n");
    verbose.push_str("@@ -1 +1 @@\n-old\n+new\n");
    for i in 0..50 {
        verbose.push_str(&format!(" context line {:02}\n", i));
    }
    verbose.push_str("diff --git a/src/tail.rs b/src/tail.rs\n@@ -2 +2 @@\n-a\n+b\n");

    for (cmd, raw) in [
        ("git status -s", short.as_str()),
        ("git status -sb", short.as_str()),
        ("git status --porcelain", short.as_str()),
        ("git status -z", nul.as_str()),
        ("git status -vv", verbose.as_str()),
    ] {
        let res = compact_at(4, cmd, raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
        assert!(
            !res.output.contains("omitted"),
            "cmd {} truncated raw status: {}",
            cmd,
            res.output
        );
        if cmd != "git status -vv" {
            assert!(
                res.output.contains(middle) || res.output.contains("src/file25.rs"),
                "cmd {} dropped middle file: {}",
                cmd,
                res.output
            );
        } else {
            assert!(
                res.output
                    .contains("diff --git a/src/file25.rs b/src/file25.rs"),
                "verbose status dropped diff: {}",
                res.output
            );
            assert!(
                res.output.contains("context line 25"),
                "verbose status dropped middle diff line: {}",
                res.output
            );
        }
    }
}

#[test]
fn git_status_ignored_files_keep_ignored_category() {
    let with_untracked = concat!(
        "On branch main\n",
        "Changes not staged for commit:\n",
        "  (use \"git add <file>...\" to update what will be committed)\n",
        "\tmodified:   a.txt\n",
        "\n",
        "Untracked files:\n",
        "  (use \"git add <file>...\" to include in what will be committed)\n",
        "\tnotes.md\n",
        "\n",
        "Ignored files:\n",
        "  (use \"git add -f <file>...\" to include in what will be committed)\n",
        "\ttarget/\n",
    );
    let out = compact_with(&GitStatusCompactor, with_untracked, "git status --ignored");
    assert!(out.contains("Ignored files:"), "{}", out);
    assert!(out.contains("target/"), "{}", out);
    assert!(!out.contains("untracked:  Ignored files:"), "{}", out);
    assert!(!out.contains("untracked:  target/"), "{}", out);
    assert!(out.contains("untracked:  notes.md"), "{}", out);

    let without_untracked = concat!(
        "On branch main\n",
        "Changes not staged for commit:\n",
        "  (use \"git add <file>...\" to update what will be committed)\n",
        "\tmodified:   a.txt\n",
        "\n",
        "Ignored files:\n",
        "  (use \"git add -f <file>...\" to include in what will be committed)\n",
        "\tignored.txt\n",
    );
    let out = compact_with(
        &GitStatusCompactor,
        without_untracked,
        "git status --ignored",
    );
    assert!(out.contains("Ignored files:"), "{}", out);
    assert!(out.contains("ignored.txt"), "{}", out);
    assert!(
        !out.contains("Changes not staged for commit:\n\tIgnored files:"),
        "{}",
        out
    );
    assert!(
        !out.contains("Changes not staged for commit:\n\tignored.txt"),
        "{}",
        out
    );
    assert!(
        out.contains("Changes not staged for commit:\n\tmodified:   a.txt"),
        "{}",
        out
    );
}

#[test]
fn git_status_show_stash_keeps_stash_count_line() {
    let raw = concat!(
        "On branch main\n",
        "Changes not staged for commit:\n",
        "  (use \"git add <file>...\" to update what will be committed)\n",
        "\tmodified:   a.txt\n",
        "Your stash currently has 1 entry\n",
    );
    let out = compact_with(&GitStatusCompactor, raw, "git status --show-stash");
    assert!(out.contains("Your stash currently has 1 entry"), "{}", out);
    assert!(
        !out.contains("\tYour stash currently has 1 entry"),
        "stash line was folded into the unstaged file list: {}",
        out
    );
    assert!(
        out.contains("Changes not staged for commit:\n\tmodified:   a.txt"),
        "{}",
        out
    );
}

#[test]
fn pytest_fail_fast_and_gradle_exclude_flags_still_compact() {
    let pytest = concat!(
        "============================= test session starts ==============================\n",
        "collected 3 items\n",
        "\n",
        "tests/test_app.py::test_ok PASSED                                        [ 33%]\n",
        "tests/test_app.py::test_broken FAILED                                    [ 66%]\n",
        "tests/test_app.py::test_later PASSED                                     [100%]\n",
        "\n",
        "=================================== FAILURES ===================================\n",
        "________________________________ test_broken _________________________________\n",
        "\n",
        ">       assert 2 == 3\n",
        "E       assert 2 == 3\n",
        "\n",
        "tests/test_app.py:9: AssertionError\n",
        "=========================== short test summary info ============================\n",
        "FAILED tests/test_app.py::test_broken - assert 2 == 3\n",
        "!!!!!!!!!!!!!!!!!!!!!!!!!! stopping after 1 failures !!!!!!!!!!!!!!!!!!!!!!!!!!!\n",
        "========================= 1 failed, 2 passed in 0.12s ==========================\n",
    );
    let res = compact_at(2, "pytest -x", pytest);
    assert_eq!(res.compactor_name, "pytest");
    assert!(res.changed, "{}", res.output);
    assert!(!res.output.contains("PASSED"), "{}", res.output);
    assert!(!res.output.contains("test_ok"), "{}", res.output);
    assert!(res.output.contains("FAILURES"), "{}", res.output);
    assert!(res.output.contains("test_broken"), "{}", res.output);
    assert!(res.output.contains("1 failed, 2 passed"), "{}", res.output);
    assert!(res.output.len() <= pytest.len());

    let gradle = concat!(
        "Starting a Gradle Daemon (subsequent builds will be faster)\n",
        "> Configure project :app\n",
        "> Task :app:compileJava\n",
        "> Task :app:compileTestJava\n",
        "> Task :app:test FAILED\n",
        "\n",
        "FAILURE: Build failed with an exception.\n",
        "\n",
        "* What went wrong:\n",
        "Execution failed for task ':app:test'.\n",
        "\n",
        "BUILD FAILED in 3s\n",
    );
    let res = compact_at(2, "./gradlew test -x lint", gradle);
    assert_eq!(res.compactor_name, "gradle");
    assert!(res.changed, "{}", res.output);
    assert!(
        !res.output.contains("Starting a Gradle Daemon"),
        "{}",
        res.output
    );
    assert!(
        !res.output.contains("> Task :app:compileJava"),
        "{}",
        res.output
    );
    for want in [
        "FAILURE:",
        "What went wrong",
        "Execution failed for task",
        "BUILD FAILED",
    ] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(res.output.len() <= gradle.len());
}

#[test]
fn level_four_preserves_middle_errors_and_head_reads() {
    let mut long_log = String::new();
    for i in 0..120 {
        if i == 60 {
            long_log.push_str("ERROR: middle step failed\n");
        } else if i == 70 {
            long_log.push_str("warning: middle warning\n");
        } else if i == 80 {
            long_log.push_str("src/app.rs:12: middle coordinate\n");
        } else {
            long_log.push_str(&format!("info: log line {}\n", i));
        }
    }
    let res = compact_at(4, "echo long", &long_log);
    assert_eq!(res.compactor_name, "truncate", "{}", res.output);
    assert!(res.output.contains("... omitted "), "{}", res.output);
    for want in [
        "ERROR: middle step failed",
        "warning: middle warning",
        "src/app.rs:12: middle coordinate",
    ] {
        assert!(
            res.output.contains(want),
            "missing {} in {}",
            want,
            res.output
        );
    }
    assert!(res.output.len() <= long_log.len());

    let res = compact_at(4, "head -n 40 src/main.rs", &long_log);
    assert_eq!(res.compactor_name, "passthrough", "{}", res.output);
    assert_eq!(res.output, long_log);

    let res = compact_at(4, "rtk read src/main.rs", &long_log);
    assert_eq!(res.compactor_name, "passthrough", "{}", res.output);
    assert_eq!(res.output, long_log);
}

#[test]
fn newline_compound_commands_passthrough() {
    let cmd = "git status\nls -la";
    assert!(!match_command(cmd, "git", "status"));
    assert!(!match_command(cmd, "ls", ""));
    let raw = "On branch main\n-rw-r--r-- 1 u g 100 Apr 1 10:00 file.txt\n";
    let res = compact_at(2, cmd, raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
}

fn compound_git_status() -> String {
    let mut s = String::from(
        "On branch main\nYour branch is up to date with 'origin/main'.\n\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n",
    );
    for i in 0..30 {
        s.push_str(&format!("\tmodified:   src/file{:02}.go\n", i));
    }
    s
}

fn compound_ls() -> String {
    let mut s = String::from("total 120\n");
    for i in 0..120 {
        s.push_str(&format!(
            "-rw-r--r-- 1 u g 100 Apr 1 10:00 file{:03}.txt\n",
            i
        ));
    }
    s
}

#[test]
fn compound_echo_separated_commands_compact_per_segment() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}---\n{}", git, ls);
    let res = compact_at(2, "git status; echo ---; ls -la", &raw);
    assert_eq!(res.compactor_name, "compound");
    assert!(res.changed);
    assert!(res.output.len() < raw.len());
    let expected = format!(
        "{}---\n{}",
        compact_at(2, "git status", &git).output,
        compact_at(2, "ls -la", &ls).output
    );
    assert_eq!(res.output, expected);
    assert!(!res.output.contains("(use \"git add"));

    let raw = format!("{}===\n{}", git, ls);
    let res = compact_at(2, "git status && echo === && ls -la", &raw);
    assert_eq!(res.compactor_name, "compound");
    assert_eq!(res.output, expected.replace("---\n", "===\n"));

    let raw = format!("{}---\n{}", git, ls);
    let res = compact_at(2, "cd /repo && git status; echo ---; ls -la", &raw);
    assert_eq!(res.compactor_name, "compound");
    assert_eq!(res.output, expected);
}

#[test]
fn compound_keeps_protected_file_read_segment() {
    let git = compound_git_status();
    let file_body = format!(
        "pub fn main() {{\n{}}}\n",
        "    println!(\"line\");\n".repeat(100)
    );
    let raw = format!("{}---\n{}", git, file_body);
    for level in [2, 4] {
        let res = compact_at(level, "git status; echo ---; cat src/main.rs", &raw);
        assert_eq!(res.compactor_name, "compound", "level {}", level);
        assert_eq!(
            res.output,
            format!(
                "{}---\n{}",
                compact_at(level, "git status", &git).output,
                file_body
            ),
            "level {}",
            level
        );
    }
}

#[test]
fn compound_split_failure_passthrough() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}{}", git, ls);
    let res = compact_at(2, "git status; echo ---; ls -la", &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);

    let raw = format!("{}---\n{}---\n", git, ls);
    let res = compact_at(2, "git status; echo ---; ls -la", &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
}

#[test]
fn compound_multiple_markers_in_order() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}---\n{}===\n{}", git, ls, git);
    let res = compact_at(
        2,
        "git status; echo ---; ls -la; echo ===; git status",
        &raw,
    );
    assert_eq!(res.compactor_name, "compound");
    assert_eq!(
        res.output,
        format!(
            "{}---\n{}===\n{}",
            compact_at(2, "git status", &git).output,
            compact_at(2, "ls -la", &ls).output,
            compact_at(2, "git status", &git).output
        )
    );
    assert!(res.output.len() < raw.len());
}

#[test]
fn compound_unmatched_segment_uses_level_rules() {
    let git = compound_git_status();
    let long_log: String = (0..100)
        .map(|i| format!("info: plain line {}\n", i))
        .collect();
    let raw = format!("{}---\n{}", long_log, git);
    let cmd = "echo start; echo ---; git status";

    let res = compact_at(2, cmd, &raw);
    assert_eq!(res.compactor_name, "compound");
    assert!(res.output.starts_with(&long_log));
    assert!(res.output.contains("\n---\n"));
    assert!(!res.output.contains("(use \"git add"));

    let res = compact_at(4, cmd, &raw);
    assert_eq!(res.compactor_name, "compound");
    assert!(res.output.contains("... omitted "));
    assert!(res.output.contains("\n---\n"));
    assert!(!res.output.contains("(use \"git add"));
    assert!(res.output.len() < raw.len());
}

struct SegmentErrorCompactor;

impl Compactor for SegmentErrorCompactor {
    fn name(&self) -> &'static str {
        "boom"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        tool_name == "Bash" && extract_command_str(tool_input).trim() == "git status"
    }

    fn compact(&self, _raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        Err("boom".to_string())
    }
}

struct ExpandCompactor;

impl Compactor for ExpandCompactor {
    fn name(&self) -> &'static str {
        "expand"
    }

    fn matches(&self, tool_name: &str, tool_input: &ToolInput) -> bool {
        tool_name == "Bash" && extract_command_str(tool_input).trim() == "ls -la"
    }

    fn compact(&self, raw: &str, _ctx: &Context) -> std::result::Result<String, String> {
        Ok(format!("{}{}", raw, "x".repeat(1000)))
    }
}

#[test]
fn compound_segment_compactor_error_keeps_raw_chunk() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}---\n{}", git, ls);
    let registry = Registry::new(vec![Box::new(SegmentErrorCompactor), Box::new(LsCompactor)]);
    let input = json!({"command": "git status; echo ---; ls -la"})
        .as_object()
        .unwrap()
        .clone();
    let res = registry.compact("Bash", &input, &raw);
    assert_eq!(res.compactor_name, "compound");
    assert_eq!(
        res.output,
        format!("{}---\n{}", git, compact_at(2, "ls -la", &ls).output)
    );
    assert!(res.changed);
}

#[test]
fn compound_segment_expansion_keeps_raw_chunk() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}---\n{}", git, ls);
    let registry = Registry::new(vec![
        Box::new(ExpandCompactor),
        Box::new(GitStatusCompactor),
    ]);
    let input = json!({"command": "git status; echo ---; ls -la"})
        .as_object()
        .unwrap()
        .clone();
    let res = registry.compact("Bash", &input, &raw);
    assert_eq!(res.compactor_name, "compound");
    assert_eq!(
        res.output,
        format!("{}---\n{}", compact_at(2, "git status", &git).output, ls)
    );
    assert!(res.changed);
    assert!(res.output.len() < raw.len());
}

#[test]
fn compound_level_zero_passthrough() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}---\n{}", git, ls);
    let res = compact_at(0, "git status; echo ---; ls -la", &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
}

#[test]
fn compound_empty_output_segment_aligns_and_compacts_later_segment() {
    let ls = compound_ls();
    let raw = format!("---\n{}", ls);
    let res = compact_at(2, "true; echo ---; ls -la", &raw);
    assert_eq!(res.compactor_name, "compound");
    assert_eq!(
        res.output,
        format!("---\n{}", compact_at(2, "ls -la", &ls).output)
    );
    assert!(res.changed);
    assert!(res.output.len() < raw.len());
}

#[test]
fn compound_trailing_mixed_segment_keeps_unmatched_output() {
    let git = compound_git_status();
    let ls = compound_ls();
    let pwd = "/repo\n";
    let mixed = format!("{}{}", ls, pwd);
    let raw = format!("{}---\n{}", git, mixed);
    let res = compact_at(2, "git status; echo ---; ls -la; pwd", &raw);
    assert_eq!(res.compactor_name, "compound");
    assert!(res.changed);
    assert!(res.output.contains("\n---\n"), "{}", res.output);
    assert!(!res.output.contains("(use \"git add"), "{}", res.output);
    assert_eq!(
        res.output,
        format!("{}---\n{}", compact_at(2, "git status", &git).output, mixed)
    );
    assert_ne!(compact_at(2, "ls -la", &ls).output, ls);
}

#[test]
fn compound_leading_mixed_segment_keeps_git_status_hints() {
    let git = compound_git_status();
    let ls = compound_ls();
    let pwd = "/repo\n";
    let mixed = format!("{}{}", git, ls);
    let raw = format!("{}---\n{}", mixed, pwd);
    let res = compact_at(2, "git status; ls -la; echo ---; pwd", &raw);
    assert_eq!(res.compactor_name, "compound");
    assert!(res.output.contains("\n---\n"), "{}", res.output);
    assert!(res.output.contains("(use \"git add"), "{}", res.output);
    assert!(res.output.contains(&git), "{}", res.output);
    assert!(res.output.contains(&ls), "{}", res.output);
    assert!(res.output.contains(pwd), "{}", res.output);
    assert_eq!(res.output, raw);
}

#[test]
fn unlabeled_git_status_and_ls_stay_unsplit() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}{}", git, ls);
    let res = compact_at(2, "git status; ls -la", &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
    assert!(res.output.contains("(use \"git add"), "{}", res.output);
}

#[test]
fn compound_mixed_cat_segment_keeps_file_body() {
    let git = compound_git_status();
    let ls = compound_ls();
    let file_body = format!(
        "pub fn main() {{\n{}}}\n",
        "    println!(\"line\");\n".repeat(100)
    );
    let mixed = format!("{}{}", ls, file_body);
    let raw = format!("{}---\n{}", git, mixed);
    let res = compact_at(2, "git status; echo ---; ls -la; cat src/main.rs", &raw);
    assert_eq!(res.compactor_name, "compound");
    assert_eq!(
        res.output,
        format!("{}---\n{}", compact_at(2, "git status", &git).output, mixed)
    );
    assert!(res.output.contains(&file_body), "{}", res.output);
}

#[test]
fn compound_trailing_marker_mismatch_passthrough() {
    let git = compound_git_status();
    let ls = compound_ls();
    let pwd = "/repo\n";
    let mixed = format!("{}{}", ls, pwd);
    let cmd = "git status; echo ---; ls -la; pwd";

    let raw = format!("{}{}", git, mixed);
    let res = compact_at(2, cmd, &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);

    let raw = format!("{}---\n{}---\n{}", git, ls, pwd);
    let res = compact_at(2, cmd, &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
}

#[test]
fn glab_json_passthrough() {
    let mut raw = String::from("{\n");
    for i in 0..60 {
        raw.push_str(&format!("  \"item{0}\": {0},\n", i));
    }
    raw.push_str("  \"end\": true\n}\n");

    let res = compact_at(2, "glab mr view 123 --json", &raw);
    assert_eq!(res.compactor_name, "glab");
    assert_eq!(res.output, raw);
    assert!(!res.changed);

    let res = compact_at(2, "glab mr view 123", &raw);
    assert_eq!(res.compactor_name, "glab");
    assert_ne!(res.output, raw);
    assert!(res.output.contains("... +"), "{}", res.output);
    assert!(res.changed);
}

#[test]
fn non_bash_registry_compact_stays_passthrough_at_levels_three_and_four() {
    let mut raw = String::new();
    for i in 0..120 {
        raw.push_str("\x1b[31mdup line\x1b[0m\ndup line\ndup line\n");
        if i == 60 {
            raw.push_str("ERROR: middle failure\n");
        }
        raw.push_str(&format!("INFO repeated log line {}\n", i));
    }
    let input: crate::compact::ToolInput = json!({"input": "x", "file_path": "a.rs"})
        .as_object()
        .unwrap()
        .clone();
    for level in [3, 4] {
        let reg = registry_at(level);
        for tool in ["apply_patch", "web_search", "mcp__memory__search", "Read"] {
            let res = reg.compact(tool, &input, &raw);
            assert_eq!(
                res.compactor_name, "passthrough",
                "level {} tool {}",
                level, tool
            );
            assert_eq!(res.output, raw, "level {} tool {}", level, tool);
            assert!(!res.changed, "level {} tool {}", level, tool);
        }
    }
}

fn assert_cmd_compactor(cmd: &str, want: &str) {
    let res = compact_at(2, cmd, "sample output\n");
    assert_eq!(res.compactor_name, want, "cmd {}", cmd);
}

fn numbered_lines(prefix: &str, n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("{} {}\n", prefix, i));
    }
    s
}

fn tiny_alternating_lines(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(if i % 2 == 0 { "a\n" } else { "b\n" });
    }
    s
}

#[test]
fn new_compactor_python_launchers_match() {
    let cases = [
        ("poetry run pytest", "pytest"),
        ("poetry run mvn test", "mvn"),
        ("poetry -C /tmp run pytest", "pytest"),
        ("poetry --directory /tmp run pytest", "pytest"),
        ("uv --directory /tmp run pytest", "pytest"),
        ("uv --project /tmp run pytest", "pytest"),
        ("uv run --frozen pytest", "pytest"),
        ("uv run --directory /tmp pytest", "pytest"),
        ("uv run -m pytest", "pytest"),
        ("uv run --module pytest", "pytest"),
        ("uv run --with httpx pytest", "pytest"),
        ("python3.12 -m pytest", "pytest"),
        ("python3.13 -m pytest", "pytest"),
        ("python3.14 -m unittest", "unittest"),
        ("uv run python -m pytest", "pytest"),
        ("poetry run python -m pytest", "pytest"),
        ("uv run -- pytest", "pytest"),
        ("poetry run -- pytest", "pytest"),
        ("poetry run -q pytest", "pytest"),
        (
            "uv run --frozen --directory /tmp --with httpx python -m pytest",
            "pytest",
        ),
        ("uv pip install foo", "py_install"),
        ("uv sync", "py_install"),
        ("uv run", "passthrough"),
        ("poetry run", "passthrough"),
        ("poetry install", "py_install"),
        ("poetry sync", "py_install"),
        ("poetry update", "py_install"),
        ("poetry add foo", "passthrough"),
        ("python -m unittest", "unittest"),
        ("python3 -m unittest", "unittest"),
    ];
    for (cmd, want) in cases {
        assert_cmd_compactor(cmd, want);
    }
}

#[test]
fn new_compactor_atomic_commands_match_with_value_flags() {
    let cases = [
        ("cargo tree", "cargo_tree"),
        ("gh pr checks", "gh"),
        ("gh pr view", "gh"),
        ("gh issue view", "gh"),
        ("gh run list", "gh"),
        ("glab mr view", "glab"),
        ("glab ci", "glab"),
        ("glab issue", "glab"),
        ("cargo +nightly tree", "cargo_tree"),
        ("cargo +stable tree", "cargo_tree"),
        ("cargo --manifest-path Cargo.toml tree", "cargo_tree"),
        ("cargo --manifest-path Cargo.toml test", "cargo"),
        ("cargo --config net.offline=true tree", "cargo_tree"),
        ("cargo --target-dir /tmp/t tree", "cargo_tree"),
        ("cargo -Zunstable-options tree", "cargo_tree"),
        ("go -C ./app test ./...", "go"),
        ("go -C ./app build", "go"),
        ("go -C=./app test", "go"),
        ("poetry -C /tmp install", "py_install"),
        ("poetry --directory /tmp install", "py_install"),
        ("pip --python /usr/bin/python3 install foo", "py_install"),
        ("pip --cache-dir /tmp install foo", "py_install"),
        ("uv --directory /tmp pip install foo", "py_install"),
        ("uv --project /tmp sync", "py_install"),
        ("gh -R owner/repo pr view", "gh"),
        ("gh --repo owner/repo pr checks", "gh"),
        ("gh --repo=owner/repo pr view", "gh"),
        ("gh --hostname ghe.example pr view", "gh"),
        ("glab -R group/proj mr view", "glab"),
        ("glab --repo group/proj ci", "glab"),
        ("glab --repo=group/proj issue", "glab"),
        ("gh --repo owner/repo auth status", "passthrough"),
        ("glab --repo group/proj auth status", "passthrough"),
        ("kubectl -n prod version", "passthrough"),
        ("pip --python /usr/bin/python3 list", "passthrough"),
        ("poetry -C /tmp add foo", "passthrough"),
        ("cargo --config net.offline=true add foo", "passthrough"),
        ("go -C ./app run .", "passthrough"),
    ];
    for (cmd, want) in cases {
        assert_cmd_compactor(cmd, want);
    }
}

#[test]
fn new_compactor_listing_and_misc_matches() {
    let cases = [
        ("curl https://example.com", "curl"),
        ("wget https://example.com", "wget"),
        ("df -h", "df"),
        ("du -sh .", "du"),
        ("kubectl get pods", "kubectl"),
        ("kubectl logs pod", "kubectl"),
        ("kubectl describe pod web", "kubectl"),
        ("pnpm list", "pkg_list"),
        ("pnpm ls", "pkg_list"),
        ("pnpm outdated", "pkg_list"),
        ("npm list", "pkg_list"),
        ("npm ls", "pkg_list"),
        ("npm outdated", "pkg_list"),
        ("yarn list", "pkg_list"),
        ("yarn ls", "pkg_list"),
        ("yarn outdated", "pkg_list"),
        ("pnpm --filter app list", "pkg_list"),
        ("pnpm -C ./app list", "pkg_list"),
        ("pnpm --dir ./app list", "pkg_list"),
        ("pnpm -F app test", "js_test"),
        ("pnpm --depth 1 list", "pkg_list"),
        ("pnpm --workspace-concurrency 2 list", "pkg_list"),
        ("npm --prefix ./app list", "pkg_list"),
        ("npm --depth 0 list", "pkg_list"),
        ("npm -w app list", "pkg_list"),
        ("npm --registry https://registry.npmjs.org list", "pkg_list"),
        ("npm --cache /tmp/npm list", "pkg_list"),
        ("npm --omit dev list", "pkg_list"),
        ("npm --userconfig /tmp/npmrc list", "pkg_list"),
        ("yarn --cwd ./app list", "pkg_list"),
        ("yarn --modules-folder /tmp/node_modules list", "pkg_list"),
        ("bun --cwd ./app test", "js_test"),
        ("bun --config ./bunfig.toml install", "js_install"),
        ("bun -c ./bunfig.toml run build", "js_build"),
        ("npm --prefix ./app test", "js_test"),
        ("pnpm --filter app test", "js_test"),
        ("yarn --cwd ./app test", "js_test"),
        ("npm --prefix ./app run build", "js_build"),
        ("pnpm -C ./app build", "js_build"),
        ("npm --prefix ./app install", "js_install"),
        ("pnpm --filter app install", "js_install"),
        ("pnpm -w list", "pkg_list"),
        ("npm --prefix ./app run lint", "passthrough"),
        ("pnpm -C ./app run lint", "passthrough"),
        ("yarn --cwd ./app run lint", "passthrough"),
        ("bun --cwd ./app run lint", "passthrough"),
        ("mix --cd /tmp compile", "mix"),
        ("mix --erl '-extra' test", "mix"),
        ("mix --sname node --cookie secret test", "mix"),
        ("mix -e '1+1' compile", "mix"),
        ("mix deps.get", "passthrough"),
        ("diff a b", "diff"),
        ("wc -l file", "wc"),
        ("ast-grep scan", "ast_grep"),
        ("playwright test", "playwright"),
        ("phpunit", "php_test"),
        ("pest", "php_test"),
        ("rspec", "rspec"),
        ("ctest", "ctest"),
        ("tox", "tox"),
    ];
    for (cmd, want) in cases {
        assert_cmd_compactor(cmd, want);
    }
}

#[test]
fn new_compactor_php_and_docker_systemctl_matches() {
    let cases = [
        ("vendor/bin/phpunit", "php_test"),
        ("./vendor/bin/phpunit", "php_test"),
        ("php vendor/bin/phpunit", "php_test"),
        ("php bin/phpunit", "php_test"),
        ("php -d memory_limit=1G vendor/bin/phpunit", "php_test"),
        ("php -dmemory_limit=1G vendor/bin/pest", "php_test"),
        ("php -c php.ini vendor/bin/phpunit", "php_test"),
        ("php8.3 vendor/bin/pest", "php_test"),
        ("php8 vendor/bin/phpunit", "php_test"),
        ("php -f vendor/bin/phpunit", "php_test"),
        ("php artisan test", "passthrough"),
        ("php -r 'echo 1;'", "passthrough"),
        ("php -r 'echo 1;' vendor/bin/phpunit", "passthrough"),
        ("php -B 'echo 1;' vendor/bin/phpunit", "passthrough"),
        ("php -rfoo vendor/bin/pest", "passthrough"),
        ("php vendor/bin/phpstan", "passthrough"),
        ("docker -H unix:///var/run/docker.sock build", "docker"),
        ("docker --host=unix:///var/run/docker.sock ps", "docker"),
        ("docker -Hunix:///var/run/docker.sock ps", "docker"),
        ("docker --host unix:///var/run/docker.sock build", "docker"),
        ("docker --context remote ps", "docker"),
        ("docker --config /tmp/docker ps", "docker"),
        ("podman --url unix:///run/podman/podman.sock ps", "docker"),
        ("podman compose -f compose.yml ps", "docker"),
        ("docker -H unix:///var/run/docker.sock compose ps", "docker"),
        (
            "docker --host=unix:///var/run/docker.sock compose -f docker-compose.yml ps",
            "docker",
        ),
        ("docker compose -f docker-compose.yml ps", "docker"),
        ("docker-compose -f docker-compose.yml ps", "docker"),
        ("systemctl -H user@host status ssh", "systemctl"),
        ("systemctl --host user@host status ssh", "systemctl"),
        ("systemctl -M mymachine status ssh", "systemctl"),
        ("systemctl --machine mymachine list-units", "systemctl"),
        ("systemctl -t service status ssh", "systemctl"),
        ("systemctl --type=service status ssh", "systemctl"),
        ("systemctl --state=running list-units", "systemctl"),
        ("systemctl -p MainPID status ssh", "systemctl"),
        ("docker build .", "docker"),
        ("docker ps", "docker"),
        ("docker compose ps", "docker"),
        ("systemctl status", "systemctl"),
        ("systemctl --user status", "systemctl"),
        (
            "docker -H unix:///var/run/docker.sock run --rm alpine",
            "passthrough",
        ),
        ("docker compose -f compose.yml up", "passthrough"),
        ("systemctl -H user@host restart ssh", "passthrough"),
    ];
    for (cmd, want) in cases {
        assert_cmd_compactor(cmd, want);
    }
}

#[test]
fn new_compactor_playwright_matches() {
    let cases = [
        ("cat playwright", "passthrough"),
        ("echo playwright", "passthrough"),
        ("cat playwright.config.ts", "passthrough"),
        ("npx playwright test", "playwright"),
        ("playwright test", "playwright"),
        ("playwright -c playwright.config.ts test", "playwright"),
        (
            "playwright --config playwright.config.ts test",
            "playwright",
        ),
        (
            "playwright --config=playwright.config.ts test",
            "playwright",
        ),
        ("playwright -c=playwright.config.ts test", "playwright"),
        ("playwright -cplaywright.config.ts test", "playwright"),
        ("playwright test --project chromium", "playwright"),
        ("npx playwright test --headed", "playwright"),
        ("playwright install", "passthrough"),
        ("playwright codegen", "passthrough"),
        ("playwright show-report", "passthrough"),
        ("playwright -c playwright.config.ts install", "passthrough"),
    ];
    for (cmd, want) in cases {
        assert_cmd_compactor(cmd, want);
    }
}

#[test]
fn lint_compactor_matches_and_implicit_commands() {
    let cases = [
        ("ruff check", "lint"),
        ("ruff check src", "lint"),
        ("ruff --config pyproject.toml check", "lint"),
        ("ruff --config=pyproject.toml check src", "lint"),
        ("ruff src", "lint"),
        ("python -m ruff check", "lint"),
        ("uv run ruff check", "lint"),
        ("ruff format src", "passthrough"),
        ("ruff format src/check", "passthrough"),
        ("ruff rule F401", "passthrough"),
        ("ruff --config check format src", "passthrough"),
        ("ruff --config check", "lint"),
        ("golangci-lint run", "lint"),
        ("golangci-lint --config .golangci.yml run", "lint"),
        ("golangci-lint -c .golangci.yml run", "lint"),
        ("golangci-lint --color never run ./...", "lint"),
        ("golangci-lint ./...", "lint"),
        ("golangci-lint version", "passthrough"),
        ("golangci-lint linters", "passthrough"),
        ("golangci-lint cache clean", "passthrough"),
        ("golangci-lint fmt", "passthrough"),
        ("ruff --version", "passthrough"),
        ("ruff check --help", "passthrough"),
        ("ruff check -h", "passthrough"),
        ("mypy --version", "passthrough"),
        ("eslint -h", "passthrough"),
        ("eslint --version", "passthrough"),
        ("biome --version", "passthrough"),
        ("golangci-lint --version", "passthrough"),
        ("mypy src", "lint"),
        ("eslint src", "lint"),
        ("biome check src", "lint"),
    ];
    for (cmd, want) in cases {
        assert_cmd_compactor(cmd, want);
    }
}

#[test]
fn wrapper_launchers_match_inner_command() {
    let cases = [
        ("timeout 20 mvn test", "mvn"),
        ("timeout 10s cargo test", "cargo"),
        ("timeout -k 5 20 pytest", "pytest"),
        ("timeout --signal=TERM 5s cargo test", "cargo"),
        ("timeout -- 20 mvn test", "mvn"),
        ("gtimeout 20 go test ./...", "go"),
        ("sudo -n mvn test", "mvn"),
        ("sudo -u root cargo test", "cargo"),
        ("sudo -E --preserve-env=FOO mvn test", "mvn"),
        ("sudo --chdir /tmp -u root pytest", "pytest"),
        ("env FOO=1 pytest", "pytest"),
        ("env -u FOO -C /tmp mvn test", "mvn"),
        ("env -i FOO=1 cargo test", "cargo"),
        ("timeout 20 sudo -u root env FOO=1 mvn test", "mvn"),
        ("timeout 20", "passthrough"),
        ("timeout --", "passthrough"),
        ("sudo -l", "passthrough"),
        ("env", "passthrough"),
    ];
    for (cmd, want) in cases {
        assert_cmd_compactor(cmd, want);
    }
}

#[test]
fn new_compactor_build_tools_and_subcommand_filters() {
    let cases = [
        ("dotnet build", "dotnet"),
        ("dotnet test", "dotnet"),
        ("dotnet restore", "dotnet"),
        ("cmake --build build", "native_build"),
        ("ninja", "native_build"),
        ("prettier --check .", "prettier"),
        ("prisma generate", "prisma"),
        ("tasklist", "tasklist"),
        ("sbt test", "sbt"),
        ("mix compile", "mix"),
        ("mix test", "mix"),
        ("dotnet --verbosity quiet build", "dotnet"),
        ("dotnet -v quiet test", "dotnet"),
        ("dotnet -c Release build", "dotnet"),
        ("dotnet --configuration Release test", "dotnet"),
        ("dotnet --framework net8.0 restore", "dotnet"),
        ("dotnet -p:Foo=Bar build", "dotnet"),
        ("dotnet -cRelease test", "dotnet"),
        ("dotnet --verbosity quiet run", "passthrough"),
        ("gh auth status", "passthrough"),
        ("glab auth status", "passthrough"),
        ("kubectl version", "passthrough"),
        ("dotnet run", "passthrough"),
        ("mix deps.get", "passthrough"),
        ("cmake -S . -B build", "passthrough"),
        ("pnpm remove foo", "passthrough"),
    ];
    for (cmd, want) in cases {
        assert_cmd_compactor(cmd, want);
    }

    let pass_raw = "noise line\nPassed! - total: 2\n";
    let res = compact_at(2, "dotnet --configuration Release test", pass_raw);
    assert_eq!(res.compactor_name, "dotnet");
    assert!(res.changed, "{}", res.output);
    assert!(res.output.contains("Passed!"), "{}", res.output);
    assert!(!res.output.contains("noise line"), "{}", res.output);

    let build_raw = "noise line\nsrc/App.cs:1:2: error CS1002\n";
    let res = compact_at(2, "dotnet -c Release build", build_raw);
    assert_eq!(res.compactor_name, "dotnet");
    assert!(res.changed, "{}", res.output);
    assert!(res.output.contains("error CS1002"), "{}", res.output);
    assert!(!res.output.contains("noise line"), "{}", res.output);
    let res = compact_at(2, "dotnet --framework net8.0 restore", build_raw);
    assert_eq!(res.compactor_name, "dotnet");
    assert!(res.changed, "{}", res.output);
    assert!(res.output.contains("error CS1002"), "{}", res.output);
}

#[test]
fn first_command_boundary_cases() {
    let argv = |parts: &[&str]| -> Vec<String> { parts.iter().map(|s| s.to_string()).collect() };
    assert_eq!(
        first_command(&argv(&["gh", "--", "pr", "view"]), &[]),
        Some("pr")
    );
    assert_eq!(
        first_command(
            &argv(&["gh", "--repo=owner/repo", "pr", "view"]),
            &["--repo"]
        ),
        Some("pr")
    );
    assert_eq!(
        first_command(&argv(&["gh", "-Rowner/repo", "pr", "view"]), &["-R"]),
        Some("pr")
    );
    assert_eq!(
        first_command(&argv(&["kubectl", "-nprod", "get", "pods"]), &["-n"]),
        Some("get")
    );
    assert_eq!(first_command(&argv(&["gh", "--repo"]), &["--repo"]), None);
    assert_eq!(first_command(&argv(&["gh", "-R"]), &["-R"]), None);
}

#[test]
fn lint_machine_outputs_and_text_formats() {
    let raw = "noise line\nsrc/main.rs:1:1: error sample\n";
    let machine_cmds = [
        "ruff check --output-format json",
        "ruff check --output-format=json-lines",
        "ruff check --output-format=github",
        "ruff check --output-format=gitlab",
        "ruff check --output-format=sarif",
        "ruff check --output-format=junit",
        "eslint -f json",
        "eslint -f json-with-metadata",
        "eslint --format json",
        "eslint --format=json",
        "eslint --format junit",
        "biome check --reporter json",
        "biome --reporter=json",
        "biome --reporter junit",
        "biome --reporter sarif",
        "biome --reporter gitlab",
        "golangci-lint run --out-format json",
        "golangci-lint run --out-format=json",
        "golangci-lint run --out-format junit-xml",
        "golangci-lint run --out-format checkstyle",
        "golangci-lint run --out-format sarif",
        "golangci-lint run --out-format code-climate",
    ];
    for cmd in machine_cmds {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "lint", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
    for cmd in [
        "ruff check --output-format concise",
        "eslint --format stylish",
    ] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "lint", "cmd {}", cmd);
        assert!(res.changed, "cmd {} out {}", cmd, res.output);
        assert!(!res.output.contains("noise line"), "cmd {}", cmd);
        assert!(
            res.output.contains("src/main.rs:1:1: error sample"),
            "cmd {} out {}",
            cmd,
            res.output
        );
    }
}

#[test]
fn curl_strips_headers_and_respects_header_flags() {
    let raw = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nhello body\n";
    let res = compact_at(2, "curl https://example.com", raw);
    assert_eq!(res.compactor_name, "curl");
    assert_eq!(res.output, "hello body\n");
    assert!(res.changed);

    let plain = "plain response\n";
    let res = compact_at(2, "curl https://example.com", plain);
    assert_eq!(res.compactor_name, "curl");
    assert_eq!(res.output, plain);
    assert!(!res.changed);

    for cmd in [
        "curl -I https://example.com",
        "curl -i https://example.com",
        "curl --head https://example.com",
        "curl --include https://example.com",
        "curl -D - https://example.com",
        "curl --dump-header=/tmp/h https://example.com",
        "curl -v https://example.com",
        "curl --verbose https://example.com",
        "curl -sSi https://example.com",
        "curl -sD - https://example.com",
        "curl -iL https://example.com",
    ] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "curl", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
    for cmd in [
        "curl -S https://example.com",
        "curl -sS https://example.com",
    ] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "curl", "cmd {}", cmd);
        assert_eq!(res.output, "hello body\n", "cmd {}", cmd);
        assert!(res.changed, "cmd {}", cmd);
    }
}

#[test]
fn wget_filters_progress_and_respects_server_response() {
    let raw = concat!(
        "Resolving example.com...\n",
        "HTTP/1.1 200 OK\n",
        "index.html 100%[====] 10K saved\n",
        "file.zip 50%[==] 5K\n",
        "saved 'index.html' [100]\n",
        "ERROR 404: Not Found\n",
    );
    let res = compact_at(2, "wget https://example.com", raw);
    assert_eq!(res.compactor_name, "wget");
    assert_eq!(
        res.output,
        "HTTP/1.1 200 OK\nsaved 'index.html' [100]\nERROR 404: Not Found\n"
    );
    assert!(res.changed);

    let plain = numbered_lines("plain", 25);
    let res = compact_at(2, "wget https://example.com", &plain);
    assert_eq!(res.compactor_name, "wget");
    assert!(res.output.contains("plain 19"), "{}", res.output);
    assert!(!res.output.contains("plain 20"), "{}", res.output);
    assert!(res.output.contains("... +5 more lines"), "{}", res.output);

    for cmd in [
        "wget -S https://example.com",
        "wget --server-response https://example.com",
        "wget -qS https://example.com",
    ] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "wget", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
}

#[test]
fn gh_glab_prisma_cli_view_cleanup_and_json_passthrough() {
    let raw = "\n────────\nrow one\n\n=====\nrow two\n";
    for cmd in ["gh pr view 1", "glab mr view 1", "prisma generate"] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.output, "row one\nrow two\n", "cmd {}", cmd);
        assert!(res.changed, "cmd {}", cmd);
    }
    let only_separators = "\n---\n====\n\n";
    for cmd in ["gh pr view 1", "glab mr view 1", "prisma generate"] {
        let res = compact_at(2, cmd, only_separators);
        assert_eq!(res.output, only_separators, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
    let long = numbered_lines("row", 45);
    for cmd in ["gh pr view 1", "glab mr view 1", "prisma generate"] {
        let res = compact_at(2, cmd, &long);
        assert_eq!(res.output.lines().count(), 41, "cmd {}", cmd);
        assert!(res.output.contains("row 0"), "cmd {}", cmd);
        assert!(res.output.contains("row 39"), "cmd {}", cmd);
        assert!(!res.output.contains("row 40"), "cmd {}", cmd);
        assert!(res.output.contains("... +5 more lines"), "cmd {}", cmd);
    }

    let json_cases = [
        "gh pr view 1 --json",
        "gh pr view 1 --json=title,body",
        "gh pr view 1 --jq",
        "gh pr view 1 --jq='.items'",
        "glab mr view 1 --json=title",
    ];
    for cmd in json_cases {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
}

#[test]
fn kubectl_output_formats_and_caps() {
    let mut table_raw = String::from("NAME READY STATUS\n");
    for i in 0..40 {
        table_raw.push_str(&format!("pod-{} 1/1 Running\n", i));
    }
    let machine_cmds = [
        "kubectl get -o json",
        "kubectl get -o yaml",
        "kubectl get -o name",
        "kubectl get -o jsonpath='{.items[*].metadata.name}'",
        "kubectl get -o jsonpath-as-json=...",
        "kubectl get -o jsonpath-file=...",
        "kubectl get -o go-template=...",
        "kubectl get -o custom-columns=...",
        "kubectl get -ojson",
        "kubectl get -o=json",
        "kubectl get --output json",
        "kubectl get --output=yaml",
    ];
    for cmd in machine_cmds {
        let res = compact_at(2, cmd, &table_raw);
        assert_eq!(res.compactor_name, "kubectl", "cmd {}", cmd);
        assert_eq!(res.output, table_raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }

    let res = compact_at(2, "kubectl get json-parser -o wide", &table_raw);
    assert_eq!(res.compactor_name, "kubectl");
    assert!(
        res.output.starts_with("NAME READY STATUS\n"),
        "{}",
        res.output
    );
    assert!(res.output.contains("pod-29 1/1 Running"), "{}", res.output);
    assert!(!res.output.contains("pod-30 1/1 Running"), "{}", res.output);
    assert!(res.output.contains("... +10 more rows"), "{}", res.output);

    let logs_raw = numbered_lines("log line", 60);
    let res = compact_at(2, "kubectl logs pod", &logs_raw);
    assert_eq!(res.compactor_name, "kubectl");
    assert!(
        res.output.starts_with("... omitted 20 lines ...\n"),
        "{}",
        res.output
    );
    assert!(res.output.contains("log line 20"), "{}", res.output);
    assert!(res.output.contains("log line 59"), "{}", res.output);
    assert!(!res.output.contains("log line 19"), "{}", res.output);

    let describe_raw = numbered_lines("describe line", 70);
    let res = compact_at(2, "kubectl describe pod web", &describe_raw);
    assert_eq!(res.compactor_name, "kubectl");
    assert!(res.output.contains("describe line 59"), "{}", res.output);
    assert!(!res.output.contains("describe line 60"), "{}", res.output);
    assert!(res.output.contains("... +10 more lines"), "{}", res.output);

    let res = compact_at(2, "kubectl -n kube-system get pods", &table_raw);
    assert_eq!(res.compactor_name, "kubectl");
    assert!(res.output.contains("... +10 more rows"), "{}", res.output);
    let res = compact_at(2, "kubectl --namespace kube-system logs pod", &logs_raw);
    assert_eq!(res.compactor_name, "kubectl");
    assert!(
        res.output.starts_with("... omitted 20 lines ...\n"),
        "{}",
        res.output
    );
    let res = compact_at(2, "kubectl --context prod describe pod web", &describe_raw);
    assert_eq!(res.compactor_name, "kubectl");
    assert!(res.output.contains("... +10 more lines"), "{}", res.output);
    let res = compact_at(2, "kubectl -nprod get pods", &table_raw);
    assert_eq!(res.compactor_name, "kubectl");
    assert!(res.output.contains("... +10 more rows"), "{}", res.output);
}

#[test]
fn listing_and_table_compactors_cap_rows_and_filter_blanks() {
    let long = numbered_lines("entry padding", 45);
    let du_long = numbered_lines("entry padding", 35);
    let cases = [
        ("cargo tree", "cargo_tree", long.as_str(), 45, 40, "crates"),
        ("du -sh .", "du", du_long.as_str(), 35, 30, "paths"),
        ("pnpm list", "pkg_list", long.as_str(), 45, 40, "packages"),
        ("wc -l file", "wc", long.as_str(), 45, 40, "counts"),
        (
            "prettier --check .",
            "prettier",
            long.as_str(),
            45,
            40,
            "files",
        ),
    ];
    for (cmd, name, raw, total, cap, label) in cases {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, name, "cmd {}", cmd);
        assert!(res.output.contains("entry padding 0"), "cmd {}", cmd);
        assert!(
            !res.output.contains(&format!("entry padding {}", total - 1)),
            "cmd {}",
            cmd
        );
        assert!(
            res.output
                .contains(&format!("... +{} more {}", total - cap, label)),
            "cmd {} out {}",
            cmd,
            res.output
        );
        assert!(res.changed, "cmd {}", cmd);
    }

    let short = "\nline one\n\nline two\nline three\n";
    for cmd in [
        "cargo tree",
        "du -sh .",
        "pnpm list",
        "wc -l file",
        "prettier --check .",
    ] {
        let res = compact_at(2, cmd, short);
        assert_eq!(res.output, short, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }

    let mut df_raw = String::from("H\n");
    for i in 0..25 {
        df_raw.push_str(&format!("dev{} 100 10 90 10% /mnt{}\n", i, i));
    }
    let res = compact_at(2, "df -h", &df_raw);
    assert_eq!(res.compactor_name, "df");
    assert!(res.output.starts_with("H\n"), "{}", res.output);
    assert!(res.output.contains("dev19 "), "{}", res.output);
    assert!(!res.output.contains("dev20 "), "{}", res.output);
    assert!(
        res.output.contains("... +5 more filesystems"),
        "{}",
        res.output
    );

    let mut tasklist_raw = String::from("Image PID Session\n");
    for i in 0..35 {
        tasklist_raw.push_str(&format!("proc{} {} Console\n", i, 1000 + i));
    }
    let res = compact_at(2, "tasklist", &tasklist_raw);
    assert_eq!(res.compactor_name, "tasklist");
    assert!(
        res.output.starts_with("Image PID Session\n"),
        "{}",
        res.output
    );
    assert!(res.output.contains("proc29 "), "{}", res.output);
    assert!(!res.output.contains("proc30 "), "{}", res.output);
    assert!(
        res.output.contains("... +5 more processes"),
        "{}",
        res.output
    );
}

#[test]
fn ast_grep_groups_diagnostics_and_json_passthrough() {
    let mut raw = String::new();
    for i in 1..=10 {
        raw.push_str(&format!("src/f0.rs:{}: error e{}\n", i, i));
    }
    for f in 1..=21 {
        raw.push_str(&format!("src/f{}.rs:1: error e\n", f));
    }
    let res = compact_at(2, "ast-grep scan", &raw);
    assert_eq!(res.compactor_name, "ast_grep");
    assert!(
        res.output.contains("... +2 more diagnostics"),
        "{}",
        res.output
    );
    assert!(res.output.contains("src/f19.rs"), "{}", res.output);
    assert!(!res.output.contains("src/f20.rs"), "{}", res.output);
    assert!(!res.output.contains("src/f0.rs:9:"), "{}", res.output);
    assert!(res.output.contains("... +2 more files"), "{}", res.output);

    let messy = "noise line\nsrc/a.rs:1: error sample\n";
    for cmd in [
        "ast-grep scan --json",
        "ast-grep scan --json=stream",
        "ast-grep scan --json=compact",
    ] {
        let res = compact_at(2, cmd, messy);
        assert_eq!(res.compactor_name, "ast_grep", "cmd {}", cmd);
        assert_eq!(res.output, messy, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
}

#[test]
fn fail_log_compactors_keep_failures_and_summary() {
    let cases = [
        ("playwright test", "playwright", "3 flaky tests"),
        ("unittest", "unittest", "OK (5 tests)"),
        ("phpunit", "php_test", "Tests: 5, OK."),
        ("pest", "php_test", "Tests: 5, OK."),
        ("rspec", "rspec", "5 examples, 0 pending"),
        ("ctest", "ctest", "100% tests passed"),
        ("tox", "tox", "congratulations"),
        ("dotnet test", "dotnet", "Passed!  - Passed: 3"),
        ("sbt test", "sbt", "success"),
    ];
    for (cmd, name, summary) in cases {
        let mut raw = String::new();
        for i in 0..15 {
            raw.push_str(&format!("error: problem {}\n", i));
            raw.push_str(&format!("warning: caution {}\n", i));
        }
        raw.push_str(summary);
        raw.push('\n');
        for i in 0..5 {
            raw.push_str(&format!("FAILED item {}\n", i));
        }
        let res = compact_at(2, cmd, &raw);
        assert_eq!(res.compactor_name, name, "cmd {}", cmd);
        assert!(res.changed, "cmd {}", cmd);
        assert!(res.output.contains("error: problem 0"), "cmd {}", cmd);
        assert!(res.output.contains("warning: caution 0"), "cmd {}", cmd);
        assert!(
            res.output.contains(summary),
            "cmd {} out {}",
            cmd,
            res.output
        );
        assert!(
            res.output.contains("... +5 more failures"),
            "cmd {} out {}",
            cmd,
            res.output
        );
        assert!(!res.output.contains("FAILED item 4"), "cmd {}", cmd);

        let plain = "plain output line\nanother plain line\n";
        let res = compact_at(2, cmd, plain);
        assert_eq!(res.compactor_name, name, "cmd {}", cmd);
        assert_eq!(res.output, plain, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
}

#[test]
fn diagnostic_grouping_and_diagnostic_flags() {
    let raw = concat!(
        "src/a.cs:1:2: error a1\n",
        "src/b.cs:1:1: error b1\n",
        "src/a.cs:2:3: warning a2\n",
        "src/b.cs:2:4: warning b2\n",
        "noise line\n",
    );
    let expected = concat!(
        "src/a.cs:1:2: error a1\n",
        "src/a.cs:2:3: warning a2\n",
        "src/b.cs:1:1: error b1\n",
        "src/b.cs:2:4: warning b2\n",
    );
    for (cmd, name) in [
        ("dotnet build", "dotnet"),
        ("dotnet restore", "dotnet"),
        ("cmake --build build", "native_build"),
        ("ninja", "native_build"),
        ("mix compile", "mix"),
        ("mix test", "mix"),
    ] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, name, "cmd {}", cmd);
        assert_eq!(res.output, expected, "cmd {}", cmd);
        assert!(res.changed, "cmd {}", cmd);
    }

    let flags = [
        "--debug",
        "--verbose",
        "--trace",
        "-vv",
        "-vvv",
        "-X",
        "-v -v",
    ];
    for (base, name) in [
        ("dotnet build", "dotnet"),
        ("dotnet restore", "dotnet"),
        ("cmake --build build", "native_build"),
        ("ninja", "native_build"),
        ("mix compile", "mix"),
        ("mix test", "mix"),
    ] {
        for flag in flags {
            let cmd = format!("{} {}", base, flag);
            let res = compact_at(2, &cmd, raw);
            assert_eq!(res.compactor_name, name, "cmd {}", cmd);
            assert_eq!(res.output, raw, "cmd {}", cmd);
            assert!(!res.changed, "cmd {}", cmd);
        }
    }
}

fn diag_file_lines(files: usize) -> String {
    let mut raw = String::new();
    for i in 0..files {
        raw.push_str(&format!("a{}.x:1:e\n", i));
    }
    raw
}

fn numbered_fail_lines(n: usize) -> String {
    let mut raw = String::new();
    for i in 0..n {
        raw.push_str(&format!("FAIL{}\n", i));
    }
    raw
}

#[test]
fn new_compactors_keep_empty_input_and_never_expand() {
    let empty_cases = [
        ("cargo tree", "cargo_tree"),
        ("gh pr checks", "gh"),
        ("glab mr view", "glab"),
        ("curl https://example.com", "curl"),
        ("wget https://example.com", "wget"),
        ("df -h", "df"),
        ("du -sh .", "du"),
        ("kubectl get pods", "kubectl"),
        ("kubectl logs pod", "kubectl"),
        ("kubectl describe pod web", "kubectl"),
        ("pnpm list", "pkg_list"),
        ("diff a b", "diff"),
        ("wc -l file", "wc"),
        ("ast-grep scan", "ast_grep"),
        ("playwright test", "playwright"),
        ("unittest", "unittest"),
        ("phpunit", "php_test"),
        ("pest", "php_test"),
        ("rspec", "rspec"),
        ("ctest", "ctest"),
        ("tox", "tox"),
        ("dotnet build", "dotnet"),
        ("dotnet test", "dotnet"),
        ("cmake --build build", "native_build"),
        ("ninja", "native_build"),
        ("prettier --check .", "prettier"),
        ("prisma generate", "prisma"),
        ("tasklist", "tasklist"),
        ("sbt test", "sbt"),
        ("mix compile", "mix"),
        ("mix test", "mix"),
        ("docker build .", "docker"),
        ("docker ps", "docker"),
        ("systemctl status", "systemctl"),
        ("ruff check src", "lint"),
        ("golangci-lint run", "lint"),
        ("python -m ruff check", "lint"),
        ("poetry run pytest", "pytest"),
        ("poetry install", "py_install"),
        ("uv pip install foo", "py_install"),
        ("python -m unittest", "unittest"),
        ("npm install", "js_install"),
        ("npm test", "js_test"),
        ("npm run build", "js_build"),
        ("cargo test", "cargo"),
        ("go test ./...", "go"),
        ("pytest", "pytest"),
    ];
    for (cmd, name) in empty_cases {
        let res = compact_at(2, cmd, "");
        assert_eq!(res.compactor_name, name, "cmd {}", cmd);
        assert_eq!(res.output, "", "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }

    let header_table = |rows: usize| -> String {
        let mut s = String::from("H\n");
        s.push_str(&tiny_alternating_lines(rows));
        s
    };
    let tiny41 = tiny_alternating_lines(41);
    let tiny31 = tiny_alternating_lines(31);
    let tiny61 = tiny_alternating_lines(61);
    let tiny21 = tiny_alternating_lines(21);
    let diag31 = diag_file_lines(31);
    let diag21 = diag_file_lines(21);
    let fails31 = numbered_fail_lines(31);
    let table_df = header_table(21);
    let table_task = header_table(31);
    let table_kubectl = header_table(31);
    let table_docker = header_table(31);
    let expansion_cases: Vec<(&str, &str, &str)> = vec![
        ("cargo tree", "cargo_tree", tiny41.as_str()),
        ("du -sh .", "du", tiny31.as_str()),
        ("wc -l file", "wc", tiny41.as_str()),
        ("prettier --check .", "prettier", tiny41.as_str()),
        ("pnpm list", "pkg_list", tiny41.as_str()),
        ("gh pr view 1", "gh", tiny41.as_str()),
        ("glab mr view 1", "glab", tiny41.as_str()),
        ("prisma generate", "prisma", tiny41.as_str()),
        ("wget https://example.com", "wget", tiny21.as_str()),
        ("kubectl logs pod", "kubectl", tiny41.as_str()),
        ("kubectl describe pod web", "kubectl", tiny61.as_str()),
        ("kubectl get pods", "kubectl", table_kubectl.as_str()),
        ("df -h", "df", table_df.as_str()),
        ("tasklist", "tasklist", table_task.as_str()),
        ("systemctl status", "systemctl", tiny41.as_str()),
        ("docker ps", "docker", table_docker.as_str()),
        ("journalctl", "journalctl", tiny41.as_str()),
        ("tail -n 1 /var/log/app.log", "log_tail", tiny41.as_str()),
        ("ast-grep scan", "ast_grep", diag21.as_str()),
        ("ruff check src", "lint", diag31.as_str()),
        ("dotnet build", "dotnet", diag21.as_str()),
        ("dotnet restore", "dotnet", diag21.as_str()),
        ("cmake --build build", "native_build", diag21.as_str()),
        ("ninja", "native_build", diag21.as_str()),
        ("mix compile", "mix", diag21.as_str()),
        ("mix test", "mix", diag21.as_str()),
        ("playwright test", "playwright", fails31.as_str()),
        ("unittest", "unittest", fails31.as_str()),
        ("phpunit", "php_test", fails31.as_str()),
        ("pest", "php_test", fails31.as_str()),
        ("rspec", "rspec", fails31.as_str()),
        ("ctest", "ctest", fails31.as_str()),
        ("tox", "tox", fails31.as_str()),
        ("dotnet test", "dotnet", fails31.as_str()),
        ("sbt test", "sbt", fails31.as_str()),
    ];
    for (cmd, name, raw) in expansion_cases {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, name, "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
}

#[test]
fn remaining_compactor_diagnostic_flags_passthrough() {
    let raw = concat!(
        "\x1b[31mnoise line\x1b[0m\n",
        "noise duplicate\n",
        "noise duplicate\n",
        "src/app.rs:10:5: error sample\n",
        "warning: caution\n",
        "src/app.rs:11:2: warning sample\n",
        "noise tail\n",
    );
    let bases = [
        ("mvn test", "mvn"),
        ("mvnd test", "mvnd"),
        ("dotnet test", "dotnet"),
        ("cargo test", "cargo"),
        ("cargo build", "cargo"),
        ("pytest", "pytest"),
        ("python -m pytest", "pytest"),
        ("./gradlew test", "gradle"),
        ("go test ./...", "go"),
        ("go build ./...", "go"),
        ("npm test", "js_test"),
        ("jest", "js_test"),
        ("npm run build", "js_build"),
        ("vite build", "js_build"),
        ("ruff check src", "lint"),
        ("eslint src", "lint"),
        ("mypy src", "lint"),
        ("biome check src", "lint"),
        ("golangci-lint run", "lint"),
    ];
    let flags = [
        "--debug",
        "--verbose",
        "--trace",
        "-vv",
        "-vvv",
        "-X",
        "-v -v",
    ];
    for (base, name) in bases {
        let baseline = compact_at(2, base, raw);
        assert_eq!(baseline.compactor_name, name, "base {}", base);
        assert!(
            baseline.changed,
            "baseline did not compact: base {} out {}",
            base, baseline.output
        );
        for flag in flags {
            let cmd = format!("{} {}", base, flag);
            let res = compact_at(2, &cmd, raw);
            assert_eq!(res.compactor_name, name, "cmd {}", cmd);
            assert_eq!(res.output, raw, "cmd {}", cmd);
            assert!(!res.changed, "cmd {}", cmd);
        }
    }
}

#[test]
fn go_test_drops_passing_lines_and_keeps_failures() {
    let raw = concat!(
        "ok  \texample.com/app\t0.123s\n",
        "?   \texample.com/app/cmd\t[no test files]\n",
        "=== RUN   TestBroken\n",
        "--- PASS: TestOk (0.00s)\n",
        "--- FAIL: TestBroken (0.00s)\n",
        "    app_test.go:12: expected 2 got 3\n",
        "panic: boom\n",
        "FAIL\texample.com/app\t0.456s\n",
        "PASS\n",
        "ok  \texample.com/other\t0.010s\n",
        "noise progress line\n",
    );
    let res = compact_at(2, "go test ./...", raw);
    assert_eq!(res.compactor_name, "go");
    assert!(res.changed, "output {}", res.output);
    for kept in [
        "--- FAIL: TestBroken",
        "app_test.go:12:",
        "panic: boom",
        "FAIL\texample.com/app",
    ] {
        assert!(
            res.output.contains(kept),
            "missing {} in {}",
            kept,
            res.output
        );
    }
    for dropped in [
        "ok  \texample.com/app",
        "?   \texample.com/app/cmd",
        "=== RUN   TestBroken",
        "--- PASS: TestOk",
        "PASS\n",
        "ok  \texample.com/other",
        "noise progress line",
    ] {
        assert!(
            !res.output.contains(dropped),
            "unexpected {} in {}",
            dropped,
            res.output
        );
    }
}

#[test]
fn go_test_all_passing_keeps_raw_output() {
    let raw = "ok  \texample.com/app\t0.1s\n?   \texample.com/cmd\t[no test files]\n";
    let res = compact_at(2, "go test ./...", raw);
    assert_eq!(res.compactor_name, "go");
    assert_eq!(res.output, raw);
    assert!(!res.changed);
}

#[test]
fn go_build_noise_only_keeps_raw_output() {
    let raw = "noise line\nanother noise\n";
    let res = compact_at(2, "go build ./...", raw);
    assert_eq!(res.compactor_name, "go");
    assert_eq!(res.output, raw);
    assert!(!res.changed);
}

#[test]
fn go_build_groups_diagnostics_and_drops_noise() {
    let raw = concat!(
        "src/a.go:1:2: error a1\n",
        "src/b.go:1:1: error b1\n",
        "src/a.go:2:3: warning a2\n",
        "noise line\n",
    );
    let expected = concat!(
        "src/a.go:1:2: error a1\n",
        "src/a.go:2:3: warning a2\n",
        "src/b.go:1:1: error b1\n",
    );
    let res = compact_at(2, "go build ./...", raw);
    assert_eq!(res.compactor_name, "go");
    assert_eq!(res.output, expected);
    assert!(res.changed);
    assert!(!res.output.contains("noise line"), "{}", res.output);
}

#[test]
fn go_dash_c_build_uses_diagnostic_grouping() {
    let raw = concat!(
        "src/a.go:1:2: error a1\n",
        "src/b.go:1:1: error b1\n",
        "src/a.go:2:3: warning a2\n",
        "noise line\n",
    );
    let expected = concat!(
        "src/a.go:1:2: error a1\n",
        "src/a.go:2:3: warning a2\n",
        "src/b.go:1:1: error b1\n",
    );
    let res = compact_at(2, "go -C ./app build", raw);
    assert_eq!(res.compactor_name, "go");
    assert_eq!(res.output, expected);
    assert!(!res.output.contains("noise line"), "{}", res.output);
}

#[test]
fn go_dash_c_test_uses_failure_line_filtering() {
    let raw = concat!(
        "ok  \texample.com/app\t0.1s\n",
        "--- FAIL: TestBroken (0.00s)\n",
        "    app_test.go:12: expected 2 got 3\n",
        "FAIL\texample.com/app\t0.2s\n",
        "?   \texample.com/app/cmd\t[no test files]\n",
    );
    let res = compact_at(2, "go -C ./app test ./...", raw);
    assert_eq!(res.compactor_name, "go");
    assert!(
        !res.output.contains("ok  \texample.com/app"),
        "{}",
        res.output
    );
    assert!(
        !res.output.contains("?   \texample.com/app/cmd"),
        "{}",
        res.output
    );
    assert!(
        res.output.contains("--- FAIL: TestBroken"),
        "{}",
        res.output
    );
    assert!(res.output.contains("app_test.go:12:"), "{}", res.output);
    assert!(
        res.output.contains("FAIL\texample.com/app"),
        "{}",
        res.output
    );
}

#[test]
fn cargo_manifest_path_test_uses_cargo_test_compaction() {
    let raw = concat!(
        "     Running unittests src/lib.rs (target/debug/deps/app-1234)\n",
        "running 2 tests\n",
        "test foo ... ok\n",
        "test bar ... FAILED\n",
        "\n",
        "failures:\n",
        "\n",
        "---- bar stdout ----\n",
        "thread 'bar' panicked at src/lib.rs:10:5:\n",
        "assertion failed\n",
        "\n",
        "failures:\n",
        "    bar\n",
        "\n",
        "test result: FAILED. 1 passed; 1 failed; 0 ignored\n",
    );
    let direct = compact_at(2, "cargo test", raw);
    let manifest = compact_at(2, "cargo --manifest-path Cargo.toml test", raw);
    assert_eq!(manifest.compactor_name, "cargo");
    assert_eq!(manifest.output, direct.output);
    let trailing = compact_at(2, "cargo test --manifest-path Cargo.toml", raw);
    assert_eq!(trailing.compactor_name, "cargo");
    assert_eq!(trailing.output, direct.output);
    assert!(
        !manifest.output.contains("test foo ... ok"),
        "{}",
        manifest.output
    );
    assert!(
        manifest.output.contains("---- bar stdout ----"),
        "{}",
        manifest.output
    );
    assert!(
        manifest.output.contains("test result: FAILED"),
        "{}",
        manifest.output
    );

    let passing = concat!(
        "     Running unittests src/lib.rs (target/debug/deps/app-1234)\n",
        "running 2 tests\n",
        "test foo ... ok\n",
        "test bar ... ok\n",
        "\n",
        "test result: ok. 2 passed; 0 failed; 0 ignored\n",
    );
    let res = compact_at(2, "cargo --manifest-path Cargo.toml test", passing);
    assert_eq!(res.compactor_name, "cargo");
    assert!(!res.output.contains("test foo ... ok"), "{}", res.output);
    assert!(res.output.contains("test result: ok"), "{}", res.output);
}

fn git_log_with_file_stats() -> String {
    let mut raw = String::new();
    for i in 0..3 {
        raw.push_str(&format!(
            "commit abc{:05}\nAuthor: Alice <alice@example.com>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\n    feat: change {}\n\n src/file{:02}.rs | 2 +-\n src/file{:02}.rs | 4 ++--\n 2 files changed, 3 insertions(+), 3 deletions(-)\n\n",
            i,
            i,
            i * 2,
            i * 2 + 1
        ));
    }
    raw
}

fn git_file_listing_lines(count: usize, style: &str) -> String {
    let mut raw = String::new();
    for i in 0..count {
        match style {
            "name-only" => raw.push_str(&format!("src/file{:02}.rs\n", i)),
            "name-status" => raw.push_str(&format!("M\tsrc/file{:02}.rs\n", i)),
            "numstat" => raw.push_str(&format!("1\t1\tsrc/file{:02}.rs\n", i)),
            "stat" => raw.push_str(&format!(" src/file{:02}.rs | 2 +-\n", i)),
            _ => unreachable!("style {}", style),
        }
    }
    raw.push_str(&format!(
        "{} files changed, {} insertions(+), {} deletions(-)\n",
        count, count, count
    ));
    raw
}

#[test]
fn git_log_listing_flags_keep_raw_at_level_two() {
    let raw = git_log_with_file_stats();
    assert!(raw.contains("src/file02.rs | 2 +-"));
    assert!(raw.contains("2 files changed, 3 insertions(+), 3 deletions(-)"));

    for flag in [
        "--numstat",
        "--shortstat",
        "--summary",
        "--raw",
        "--dirstat",
        "--compact-summary",
        "--name-status",
    ] {
        let cmd = format!("git log {} -n 3", flag);
        let res = compact_at(2, &cmd, &raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
        assert!(
            res.output.contains("src/file02.rs | 2 +-"),
            "cmd {} dropped middle file stat: {}",
            cmd,
            res.output
        );
        assert!(
            res.output
                .contains("2 files changed, 3 insertions(+), 3 deletions(-)"),
            "cmd {} dropped file count line: {}",
            cmd,
            res.output
        );
        assert!(
            !res.output.lines().any(|l| l.contains("abc00000")
                && l.contains("Alice")
                && l.contains("feat: change 0")),
            "cmd {} collapsed into single-line commits: {}",
            cmd,
            res.output
        );
    }
}

#[test]
fn git_diff_numstat_long_listing_keeps_raw_at_level_two() {
    let mut raw = String::new();
    for i in 0..40 {
        let path = format!("src/file{:02}.rs", i);
        raw.push_str(&format!(
            "diff --git a/{} b/{}\n1\t1\t{}\n--- a/{}\n+++ b/{}\n@@ -1 +1 @@\n-old\n+new\n",
            path, path, path, path, path
        ));
    }
    assert!(raw.lines().count() > 160);
    assert!(raw.contains("src/file20.rs"));

    let res = compact_at(2, "git diff --numstat", &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
    assert!(!res.changed);
    assert!(!res.output.contains("more diff lines"), "{}", res.output);
    assert!(!res.output.contains("more files"), "{}", res.output);
    assert!(res.output.contains("1\t1\tsrc/file20.rs"), "{}", res.output);
}

#[test]
fn git_diff_and_show_listing_flags_keep_raw_at_level_two() {
    let raw = concat!(
        "commit abc1234567890\n",
        "Author: Alice <alice@example.com>\n",
        "\n",
        "    fix: rename files\n",
        "\n",
        "diff --git a/src/file00.rs b/src/file00.rs\n",
        "M\tsrc/file00.rs\n",
        "diff --git a/src/file25.rs b/src/file25.rs\n",
        "M\tsrc/file25.rs\n",
        "diff --git a/src/file49.rs b/src/file49.rs\n",
        "M\tsrc/file49.rs\n",
        " 3 files changed, 3 insertions(+), 3 deletions(-)\n",
    );
    for cmd in [
        "git diff --name-status",
        "git diff --shortstat",
        "git diff --summary",
        "git diff --raw",
        "git diff --dirstat",
        "git diff --compact-summary",
        "git show --stat HEAD",
        "git show --numstat HEAD",
        "git show --shortstat HEAD",
        "git show --summary HEAD",
        "git show --raw HEAD",
        "git show --dirstat HEAD",
        "git show --compact-summary HEAD",
    ] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
        assert!(res.output.contains("src/file25.rs"), "cmd {}", cmd);
        assert!(
            res.output.contains("3 files changed"),
            "cmd {} dropped summary: {}",
            cmd,
            res.output
        );
    }
}

#[test]
fn git_listing_long_lists_keep_middle_at_level_four() {
    for (cmd, style) in [
        ("git diff --name-only", "name-only"),
        ("git diff --stat", "stat"),
        ("git diff --name-status", "name-status"),
        ("git diff --numstat", "numstat"),
        ("git show --stat HEAD", "stat"),
        ("git show --name-only HEAD", "name-only"),
        ("git log --name-only", "name-only"),
        ("git log --name-status", "name-status"),
        ("git log --numstat", "numstat"),
    ] {
        let raw = git_file_listing_lines(60, style);
        assert!(raw.contains("src/file30.rs"), "cmd {}", cmd);
        let res = compact_at(4, cmd, &raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
        assert!(
            !res.output.contains("omitted"),
            "cmd {} truncated raw listing: {}",
            cmd,
            res.output
        );
        assert!(
            res.output.contains("src/file30.rs"),
            "cmd {} dropped middle file: {}",
            cmd,
            res.output
        );
    }
}

#[test]
fn git_log_stat_long_listing_keeps_all_stat_lines_at_level_four() {
    let mut raw = String::from(
        "commit abc1234567890\nAuthor: Alice <alice@example.com>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\n    feat: many files\n\n",
    );
    for i in 0..170 {
        raw.push_str(&format!(" src/file{:03}.rs | 2 +-\n", i));
    }
    raw.push_str("170 files changed, 170 insertions(+), 170 deletions(-)\n");
    assert!(raw.lines().count() > 160);

    let res = compact_at(4, "git log --stat", &raw);
    assert_eq!(res.compactor_name, "git_log");
    assert_eq!(res.output, raw);
    assert!(!res.changed);
    assert_eq!(
        res.output.lines().filter(|l| l.contains("| 2 +-")).count(),
        170
    );
    assert!(res.output.contains("src/file085.rs | 2 +-"));
    assert!(res
        .output
        .contains("170 files changed, 170 insertions(+), 170 deletions(-)"));
    assert!(!res.output.contains("omitted"), "{}", res.output);
    assert!(!res.output.contains("more diff lines"), "{}", res.output);
}

#[test]
fn git_listing_flags_in_paths_still_use_original_compactors() {
    let diff_raw = concat!(
        "diff --git a/src/app.rs b/src/app.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/src/app.rs\n",
        "+++ b/src/app.rs\n",
        "@@ -1 +1 @@\n",
        "-old\n",
        "+new\n",
    );
    let mut full_log = String::new();
    for i in 0..25 {
        full_log.push_str(&format!(
            "commit abc{:04}\nAuthor: Alice <alice@example.com>\nDate:   Mon Jan 1 00:00:00 2024 +0000\n\n    fix: change {}\n\n",
            i, i
        ));
    }

    for cmd in ["git log -- docs/numstat.md", "git log -- docs/dirstat.md"] {
        let res = compact_at(2, cmd, &full_log);
        assert_eq!(res.compactor_name, "git_log", "cmd {}", cmd);
        assert!(res.changed, "cmd {}", cmd);
        assert!(res.output.contains("... +5 more commits"), "cmd {}", cmd);
        assert!(res.output.len() <= full_log.len(), "cmd {}", cmd);
    }
    for cmd in [
        "git diff -- docs/numstat.md",
        "git diff -- docs/compact-summary.md",
    ] {
        let res = compact_at(2, cmd, diff_raw);
        assert_eq!(res.compactor_name, "git_diff", "cmd {}", cmd);
        assert!(res.changed, "cmd {}", cmd);
        assert!(!res.output.contains("diff --git"), "cmd {}", cmd);
        assert!(res.output.contains("+new"), "cmd {}", cmd);
    }
    let res = compact_at(2, "git show HEAD -- docs/raw.md", diff_raw);
    assert_eq!(res.compactor_name, "git_show");
    assert!(res.changed);
    assert!(!res.output.contains("diff --git"), "{}", res.output);
    assert!(res.output.contains("+new"), "{}", res.output);
}

#[test]
fn git_global_c_flag_listing_keeps_raw() {
    let diff_raw = git_file_listing_lines(30, "name-status");
    let log_raw = git_log_with_file_stats();
    for (cmd, raw) in [
        ("git diff --stat", diff_raw.as_str()),
        ("git -C /repo diff --stat", diff_raw.as_str()),
        ("git log --numstat", log_raw.as_str()),
        ("git -C /repo log --numstat", log_raw.as_str()),
    ] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
    assert_eq!(
        compact_at(2, "git -C /repo diff --stat", &diff_raw).output,
        compact_at(2, "git diff --stat", &diff_raw).output
    );
    assert_eq!(
        compact_at(2, "git -C /repo log --numstat", &log_raw).output,
        compact_at(2, "git log --numstat", &log_raw).output
    );
}

#[test]
fn cargo_test_x_still_compacts_and_verbose_passthrough() {
    let raw = concat!(
        "     Running unittests src/lib.rs (target/debug/deps/app-1234)\n",
        "running 2 tests\n",
        "test foo ... ok\n",
        "test bar ... FAILED\n",
        "\n",
        "failures:\n",
        "\n",
        "---- bar stdout ----\n",
        "thread 'bar' panicked at src/lib.rs:10:5:\n",
        "assertion failed\n",
        "\n",
        "failures:\n",
        "    bar\n",
        "\n",
        "test result: FAILED. 1 passed; 1 failed; 0 ignored\n",
    );
    let direct = compact_at(2, "cargo test", raw);
    let res = compact_at(2, "cargo test -x", raw);
    assert_eq!(res.compactor_name, "cargo");
    assert!(res.changed, "{}", res.output);
    assert_eq!(res.output, direct.output);
    assert!(!res.output.contains("test foo ... ok"), "{}", res.output);
    assert!(
        res.output.contains("---- bar stdout ----"),
        "{}",
        res.output
    );
    assert!(res.output.contains("test result: FAILED"), "{}", res.output);
    assert!(res.output.len() <= raw.len());

    let verbose = compact_at(2, "cargo test -vv", raw);
    assert_eq!(verbose.compactor_name, "cargo");
    assert!(!verbose.changed);
    assert_eq!(verbose.output, raw);
}

fn unmatched_json_cmd() -> &'static str {
    "python3 dump_payload.py"
}

fn pretty_json_object() -> String {
    "{\n  \"z\": 1,\n  \"a\": 1e2,\n  \"nested\": {\n    \"b\": true\n  }\n}\n".to_string()
}

fn long_json_array() -> String {
    let mut s = String::from("[\n");
    for i in 0..180 {
        if i > 0 {
            s.push_str(",\n");
        }
        s.push_str(&format!(
            "  {{\"id\":{i},\"name\":\"item-{i:04}\",\"n\":1e2}}"
        ));
    }
    s.push_str("\n]\n");
    s
}

fn long_json_object() -> String {
    let mut s = String::from("{\n");
    for i in 0..220 {
        s.push_str(&format!("  \"k{i:03}\": \"{}\",\n", "v".repeat(18)));
    }
    s.push_str("  \"end\": 1e2\n}\n");
    s
}

fn long_single_line(fill: char, n: usize) -> String {
    format!("{}\n", fill.to_string().repeat(n))
}

#[test]
fn unmatched_pretty_json_minifies_and_keeps_tokens() {
    let raw = pretty_json_object();
    let res = compact_at(2, unmatched_json_cmd(), &raw);
    assert_eq!(res.compactor_name, "json");
    assert!(res.changed);
    assert!(res.output.len() < raw.len(), "{}", res.output);
    serde_json::from_str::<serde_json::Value>(res.output.trim()).unwrap();
    assert!(res.output.contains("1e2"), "{}", res.output);
    assert!(!res.output.contains("100"), "{}", res.output);
    let z = res.output.find("\"z\"").expect("z");
    let a = res.output.find("\"a\"").expect("a");
    let nested = res.output.find("\"nested\"").expect("nested");
    let b = res.output.find("\"b\"").expect("b");
    assert!(z < a && a < nested && nested < b, "{}", res.output);
}

#[test]
fn compact_json_passthrough_is_repeat_stable() {
    let raw = "{\"z\":1,\"a\":1e2,\"nested\":{\"b\":true}}\n";
    let first = compact_at(4, unmatched_json_cmd(), raw);
    assert_eq!(first.compactor_name, "passthrough");
    assert_eq!(first.output, raw);
    assert!(!first.changed);
    let second = compact_at(4, unmatched_json_cmd(), &first.output);
    assert_eq!(second.output, first.output);
    assert_eq!(second.output.as_bytes(), raw.as_bytes());
}

#[test]
fn level_four_long_json_array_truncates_items_and_stays_parseable() {
    let raw = long_json_array();
    assert!(raw.len() > 4000, "len {}", raw.len());
    let res = compact_at(4, unmatched_json_cmd(), &raw);
    assert_eq!(res.compactor_name, "json", "{}", res.output);
    assert!(res.changed);
    assert!(
        res.output.contains("... omitted ") && res.output.contains(" items ..."),
        "{}",
        res.output
    );
    serde_json::from_str::<serde_json::Value>(res.output.trim()).unwrap();
    assert!(res.output.len() < raw.len());
    assert!(res.output.contains("1e2"), "{}", res.output);

    let low = compact_at(2, unmatched_json_cmd(), &raw);
    assert_eq!(low.compactor_name, "json");
    assert!(!low.output.contains("omitted"), "{}", low.output);
    serde_json::from_str::<serde_json::Value>(low.output.trim()).unwrap();
}

#[test]
fn long_json_object_only_minifies() {
    let raw = long_json_object();
    assert!(raw.len() > 4000, "len {}", raw.len());
    let res = compact_at(4, unmatched_json_cmd(), &raw);
    assert_eq!(res.compactor_name, "json", "{}", res.output);
    assert!(res.changed);
    assert!(!res.output.contains("omitted"), "{}", res.output);
    assert!(!res.output.contains("... omitted"), "{}", res.output);
    serde_json::from_str::<serde_json::Value>(res.output.trim()).unwrap();
    assert!(res.output.contains("1e2"), "{}", res.output);
    assert!(res.output.starts_with("{\"k000\":"), "{}", res.output);
    assert!(res.output.len() < raw.len());
}

#[test]
fn json_file_rtk_and_yaml_stay_passthrough() {
    let json = pretty_json_object();
    for cmd in ["cat data.json", "rtk python3 dump_payload.py"] {
        let res = compact_at(4, cmd, &json);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, json, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
    let yaml = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: demo\n";
    let res = compact_at(4, "mycli dump --output yaml", yaml);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, yaml);
    assert!(!res.changed);
}

#[test]
fn unwrapped_git_log_commands_match_git_log() {
    let raw = std::process::Command::new("git")
        .args(["log", "-n", "12"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("git log");
    assert!(raw.status.success(), "git log failed");
    let raw = String::from_utf8_lossy(&raw.stdout).into_owned();
    assert!(raw.contains("commit "), "{}", raw);
    let direct = compact_at(2, "git log", &raw);
    assert_eq!(direct.compactor_name, "git_log");
    for cmd in [
        r#"M=git && "$M" log"#,
        "nice -n 10 git log",
        "nohup git log",
        "for f in a b; do git log; done",
    ] {
        assert_cmd_compactor(cmd, "git_log");
        let res = compact_at(2, cmd, &raw);
        assert_eq!(res.compactor_name, "git_log", "cmd {}", cmd);
        assert_eq!(res.output, direct.output, "cmd {}", cmd);
    }
}

#[test]
fn nice_wrapper_does_not_raise_git_reflog_cap() {
    let mut raw = String::new();
    for i in 0..25 {
        raw.push_str(&format!("abc{:05} HEAD@{{{}}}: commit: msg {}\n", i, i, i));
    }
    let direct = compact_at(2, "git reflog", &raw);
    assert_eq!(direct.compactor_name, "git_reflog");
    assert!(direct.output.contains("... +"), "{}", direct.output);
    let wrapped = compact_at(2, "nice -n 30 git reflog", &raw);
    assert_eq!(wrapped.compactor_name, "git_reflog");
    assert_eq!(wrapped.output, direct.output);
    let raised = compact_at(2, "git reflog -n 30", &raw);
    assert_eq!(raised.output, raw);
}

#[test]
fn default_expansion_assignment_is_not_treated_as_program_name() {
    let cmd = r#"M="${MULTICA_CLI_PATH:-multica}" && "$M" issue list"#;
    assert!(!match_command(cmd, "multica", "issue"));
    assert_cmd_compactor(cmd, "passthrough");
    let res = compact_at(2, cmd, "issue one\nissue two\n");
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, "issue one\nissue two\n");
}

#[test]
fn expanded_compound_markers_split_segments() {
    let git = compound_git_status();
    let ls = compound_ls();
    let cases = [
        ("git status; echo \"### 确认要点\"; ls", "### 确认要点"),
        (
            "git status; echo \"=== 确认要点 ===\"; ls",
            "=== 确认要点 ===",
        ),
        ("git status; printf '%s\\n' '-- xxx --'; ls", "-- xxx --"),
    ];
    for (cmd, marker) in cases {
        let raw = format!("{}{}\n{}", git, marker, ls);
        let res = compact_at(2, cmd, &raw);
        assert_eq!(res.compactor_name, "compound", "cmd {}", cmd);
        assert_eq!(
            res.output,
            format!(
                "{}{}\n{}",
                compact_at(2, "git status", &git).output,
                marker,
                compact_at(2, "ls", &ls).output
            ),
            "cmd {}",
            cmd
        );
        assert!(res.output.len() < raw.len(), "cmd {}", cmd);
    }
}

#[test]
fn labeled_gbk2_compound_splits_and_keeps_separator() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}===GBK2\n{}", git, ls);
    let res = compact_at(2, "git status; echo ===GBK2; ls -la", &raw);
    assert_eq!(res.compactor_name, "compound");
    assert_eq!(
        res.output,
        format!(
            "{}===GBK2\n{}",
            compact_at(2, "git status", &git).output,
            compact_at(2, "ls -la", &ls).output
        )
    );
    assert!(res.output.contains("===GBK2\n"));
}

#[test]
fn labeled_compound_marker_variants_split() {
    let git = compound_git_status();
    let ls = compound_ls();
    let cases = [
        (
            "git status; echo '--- repo status'; ls -la",
            "--- repo status",
        ),
        ("git status; echo ====; ls -la", "===="),
        ("git status; echo '=== OPS ==='; ls -la", "=== OPS ==="),
        ("git status; echo \"---FILES---\"; ls -la", "---FILES---"),
    ];
    for (cmd, marker) in cases {
        let raw = format!("{}{}\n{}", git, marker, ls);
        let res = compact_at(2, cmd, &raw);
        assert_eq!(res.compactor_name, "compound", "cmd {}", cmd);
        assert!(res.output.contains(&format!("{}\n", marker)), "cmd {}", cmd);
        assert_eq!(
            res.output,
            format!(
                "{}{}\n{}",
                compact_at(2, "git status", &git).output,
                marker,
                compact_at(2, "ls -la", &ls).output
            ),
            "cmd {}",
            cmd
        );
    }
}

#[test]
fn unsafe_echo_markers_keep_whole_output() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}{}", git, ls);
    for cmd in [
        "git status; echo playwright; ls -la",
        "git status; echo hi; ls -la",
        "git status; echo ===$HOME; ls -la",
        "git status; echo '=== $(ls)'; ls -la",
    ] {
        let res = compact_at(2, cmd, &raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
}

#[test]
fn labeled_compound_marker_mismatch_passthrough() {
    let git = compound_git_status();
    let ls = compound_ls();
    let raw = format!("{}{}", git, ls);
    let res = compact_at(2, "git status; echo ===GBK2; ls -la", &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);

    let raw = format!("{}===GBK2\n{}===GBK2\n", git, ls);
    let res = compact_at(2, "git status; echo ===GBK2; ls -la", &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
}

#[test]
fn labeled_compound_keeps_protected_file_read_segment() {
    let git = compound_git_status();
    let file_body = format!(
        "pub fn main() {{\n{}}}\n",
        "    println!(\"line\");\n".repeat(100)
    );
    let raw = format!("{}===GBK2\n{}", git, file_body);
    for level in [2, 4] {
        let res = compact_at(level, "git status; echo ===GBK2; cat src/main.rs", &raw);
        assert_eq!(res.compactor_name, "compound", "level {}", level);
        assert_eq!(
            res.output,
            format!(
                "{}===GBK2\n{}",
                compact_at(level, "git status", &git).output,
                file_body
            ),
            "level {}",
            level
        );
    }
}

#[test]
fn level_four_single_line_over_4000_chars_is_truncated() {
    let raw = long_single_line('x', 4500);
    assert!(raw.len() > 4000);
    let res = compact_at(4, "echo longline", &raw);
    assert_eq!(res.compactor_name, "truncate", "{}", res.output);
    assert!(res.changed);
    assert!(
        res.output.contains("... omitted ") && res.output.contains(" chars ..."),
        "{}",
        res.output
    );
    assert!(res.output.len() <= raw.len());
}

#[test]
fn level_two_single_line_over_4000_chars_passthrough() {
    let raw = long_single_line('x', 4500);
    let res = compact_at(2, "echo longline", &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
    assert!(!res.changed);
}

#[test]
fn level_four_protected_outputs_are_not_char_truncated() {
    let raw = long_single_line('y', 4500);
    for cmd in [
        "cat /tmp/app.log",
        "rtk read src/main.rs",
        "mycli dump --output yaml",
    ] {
        let res = compact_at(4, cmd, &raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
    let json = long_json_array();
    let res = compact_at(4, unmatched_json_cmd(), &json);
    assert_eq!(res.compactor_name, "json");
    serde_json::from_str::<serde_json::Value>(res.output.trim()).unwrap();
    assert!(!res.output.contains(" chars ..."), "{}", res.output);
}

#[test]
fn level_four_info_few_line_logs_still_char_truncate() {
    let raw = format!("[INFO] {}\n[INFO] done\n", "z".repeat(4500));
    assert!(raw.len() > 4000);
    let res = compact_at(4, "echo info-log", &raw);
    assert_eq!(res.compactor_name, "truncate", "{}", res.output);
    assert!(
        res.output.contains("... omitted ") && res.output.contains(" chars ..."),
        "{}",
        res.output
    );
    assert!(res.output.starts_with("[INFO] "), "{}", res.output);
    assert!(res.output.len() <= raw.len());
}

fn compact_tool_at(
    level: i64,
    tool: &str,
    input: serde_json::Value,
    raw: &str,
) -> crate::compact::CompactResult {
    registry_at(level).compact(tool, input.as_object().unwrap(), raw)
}

fn truncated_json_payload(prefix: &str, len: usize) -> String {
    let mut raw = prefix.to_string();
    while raw.len() < len {
        raw.push_str("\"k\":\"vvvvvvvvvv\",");
    }
    raw.truncate(len);
    assert_eq!(raw.len(), len);
    assert!(
        serde_json::from_str::<serde_json::Value>(raw.trim()).is_err(),
        "fixture must stay invalid JSON"
    );
    raw
}

#[test]
fn level_four_truncated_json_object_falls_back_to_char_truncate() {
    let raw = truncated_json_payload("{\"rows\":[", 40215);
    let res = compact_at(4, "python3 dump_payload.py --output json", &raw);
    assert_eq!(res.compactor_name, "truncate", "{}", res.output);
    assert!(res.changed);
    assert!(
        res.output.contains("... omitted ") && res.output.contains(" chars ..."),
        "{}",
        res.output
    );
    assert!(res.output.len() <= raw.len());
    assert!(res.passthrough_reason.is_empty());
}

#[test]
fn level_four_truncated_json_array_falls_back_to_char_truncate() {
    let raw = truncated_json_payload("[{\"id\":1},", 4500);
    let res = compact_at(4, "python3 dump_payload.py --output json", &raw);
    assert_eq!(res.compactor_name, "truncate", "{}", res.output);
    assert!(
        res.output.contains("... omitted ") && res.output.contains(" chars ..."),
        "{}",
        res.output
    );
    assert!(res.output.len() <= raw.len());
}

#[test]
fn level_four_output_json_plain_log_falls_back_to_unmatched_truncate() {
    let raw = long_single_line('x', 4500);
    let res = compact_at(4, "python3 dump_payload.py --output json", &raw);
    assert_eq!(res.compactor_name, "truncate", "{}", res.output);
    assert!(
        res.output.contains("... omitted ") && res.output.contains(" chars ..."),
        "{}",
        res.output
    );
    assert!(res.output.len() <= raw.len());
}

#[test]
fn level_two_truncated_json_stays_passthrough() {
    let raw = truncated_json_payload("{\"rows\":[", 40215);
    let res = compact_at(2, "python3 dump_payload.py --output json", &raw);
    assert_eq!(res.compactor_name, "passthrough");
    assert_eq!(res.output, raw);
    assert!(!res.changed);
    assert_eq!(res.passthrough_reason, "json/invalid");
}

#[test]
fn cat_and_rtk_truncated_json_stay_passthrough() {
    let raw = truncated_json_payload("{\"rows\":[", 4500);
    for cmd in ["cat data.json", "rtk python3 dump_payload.py --output json"] {
        let res = compact_at(4, cmd, &raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.output, raw, "cmd {}", cmd);
        assert!(!res.changed, "cmd {}", cmd);
    }
    assert_eq!(
        compact_at(4, "cat data.json", &raw).passthrough_reason,
        "protected_file_body"
    );
    assert_eq!(
        compact_at(4, "rtk python3 dump_payload.py --output json", &raw).passthrough_reason,
        "rtk"
    );
}

#[test]
fn passthrough_reasons_cover_protection_and_machine_readable_cases() {
    let body = "file body\n";
    assert_eq!(
        compact_at(2, "cat README.md", body).passthrough_reason,
        "protected_file_body"
    );
    assert_eq!(
        compact_tool_at(2, "Read", json!({"file_path": "a.rs"}), body).passthrough_reason,
        "protected_file_body"
    );
    for tool in ["apply_patch", "mcp__memory__search"] {
        let res = compact_tool_at(2, tool, json!({"input": "x"}), body);
        assert_eq!(res.compactor_name, "passthrough", "tool {}", tool);
        assert_eq!(res.passthrough_reason, "non_bash", "tool {}", tool);
    }
    for (cmd, raw) in [
        (
            "git status --porcelain",
            " M src/main.rs\n?? docs/testing/pending.md\n",
        ),
        (
            "git diff --stat",
            " src/main.rs | 2 +-\n 1 file changed, 1 insertion(+), 1 deletion(-)\n",
        ),
        (
            "mycli dump --output yaml",
            "apiVersion: v1\nkind: ConfigMap\n",
        ),
    ] {
        let res = compact_at(2, cmd, raw);
        assert_eq!(res.compactor_name, "passthrough", "cmd {}", cmd);
        assert_eq!(res.passthrough_reason, "machine_readable", "cmd {}", cmd);
    }
    assert_eq!(
        compact_at(2, "rtk git status", "On branch main\n").passthrough_reason,
        "rtk"
    );
    assert_eq!(
        compact_at(0, "git status", "On branch main\n").passthrough_reason,
        "level_off"
    );
    let compact_json = "{\"z\":1,\"a\":1e2,\"nested\":{\"b\":true}}\n";
    let json_res = compact_at(4, unmatched_json_cmd(), compact_json);
    assert_eq!(json_res.compactor_name, "passthrough");
    assert_eq!(json_res.passthrough_reason, "json/no_savings");
    let short = compact_at(2, "echo hi", "hi\n");
    assert_eq!(short.compactor_name, "passthrough");
    assert_eq!(short.passthrough_reason, "unmatched_short");
}
