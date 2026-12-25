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
        out.trim().split('\n').last().unwrap(),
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
        out.trim().split('\n').last().unwrap(),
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
        out.trim().split('\n').last().unwrap(),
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
        out.trim().split('\n').last().unwrap(),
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
        out.trim().split('\n').last().unwrap(),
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
        out.trim().split('\n').last().unwrap(),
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

#[test]
fn registry_command_coverage_matches() {
    let raw = "[INFO] Building app 1.0\n[INFO] BUILD SUCCESS\n[WARNING] deprecated\n";
    let cases = [
        ("mvn -q test", "mvn"),
        ("./mvnw package", "mvn"),
        ("mvnw.cmd verify", "mvn"),
        ("mvnd verify", "mvnd"),
        ("mvnd.cmd test", "mvnd"),
        ("rtk mvn test", "mvn"),
        ("rtk mvnd test", "mvnd"),
        ("gradlew test", "gradle"),
        ("./gradlew build", "gradle"),
        ("rtk gradlew test", "gradle"),
        ("cargo test", "cargo"),
        ("rtk cargo test", "cargo"),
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
