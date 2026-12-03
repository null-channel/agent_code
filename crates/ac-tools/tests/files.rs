//! The file tools: read, write, edit, glob, grep. Normal paths, failures,
//! path escapes (including through symlinks) and permission denial.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::model::ToolContent;
use ac_tools::{Action, ModelPart, ToolOutcome, ToolRegistry, ToolResult};
use common::{Policy, TestCx};
use serde_json::json;

async fn run(cx: &TestCx, tool: &str, input: serde_json::Value) -> ToolResult {
    ToolRegistry::with_builtins().run(tool, input, cx).await
}

fn diff(r: &ToolResult) -> &ac_protocol::model::ToolDiff {
    match &r.content[0] {
        ToolContent::Diff(d) => d,
        other => panic!("expected a diff, got {other:?}"),
    }
}

// ---- read ----

#[tokio::test]
async fn read_whole_file_with_line_numbers() {
    let cx = TestCx::new();
    cx.write("src/a.txt", "one\ntwo\nthree\n");
    let r = run(&cx, "read", json!({"path": "src/a.txt"})).await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    let t = r.model_text();
    assert!(t.contains("     1\tone\n     2\ttwo\n     3\tthree"), "{t}");
    assert_eq!(r.locations[0].path, "src/a.txt");
    let asks = cx.asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].action, Action::Read);
    assert!(!asks[0].outside_workspace);
}

#[tokio::test]
async fn read_line_range() {
    let cx = TestCx::new();
    let text: String = (1..=10).map(|i| format!("line{i}\n")).collect();
    cx.write("a.txt", &text);
    let r = run(
        &cx,
        "read",
        json!({"path": "a.txt", "offset": 4, "limit": 2}),
    )
    .await;
    let t = r.model_text();
    assert!(t.contains("     4\tline4\n     5\tline5\n"), "{t}");
    assert!(!t.contains("line6"));
    assert!(t.contains("lines 4-5 of 10"), "{t}");
    assert_eq!(r.locations[0].line, Some(4));
}

#[tokio::test]
async fn read_offset_past_end_fails() {
    let cx = TestCx::new();
    cx.write("a.txt", "x\n");
    let r = run(&cx, "read", json!({"path": "a.txt", "offset": 5})).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("past the end"));
}

#[tokio::test]
async fn read_missing_file_fails() {
    let cx = TestCx::new();
    let r = run(&cx, "read", json!({"path": "nope.txt"})).await;
    assert!(r.is_error());
    assert!(
        r.model_text().contains("Cannot read nope.txt"),
        "{}",
        r.model_text()
    );
}

#[tokio::test]
async fn read_directory_fails() {
    let cx = TestCx::new();
    cx.write("d/a.txt", "x");
    let r = run(&cx, "read", json!({"path": "d"})).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("is a directory"));
}

#[tokio::test]
async fn read_size_cap() {
    let cx = TestCx::new();
    cx.write("big.txt", &"x".repeat(200));
    let mut reg = ToolRegistry::new();
    reg.register(std::sync::Arc::new(ac_tools::builtin::ReadTool {
        max_file_bytes: 100,
        ..Default::default()
    }))
    .unwrap();
    let r = reg.run("read", json!({"path": "big.txt"}), &cx).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("byte limit"), "{}", r.model_text());
}

#[tokio::test]
async fn read_binary_file_is_refused() {
    let cx = TestCx::new();
    std::fs::write(cx.dir.path().join("b.bin"), [0u8, 1, 2, 3]).unwrap();
    let r = run(&cx, "read", json!({"path": "b.bin"})).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("binary"));
}

#[tokio::test]
async fn read_image_returns_an_image() {
    let cx = TestCx::new();
    let png = [0x89u8, b'P', b'N', b'G', 0, 0, 0, 0];
    std::fs::write(cx.dir.path().join("pic.png"), png).unwrap();
    let r = run(&cx, "read", json!({"path": "pic.png"})).await;
    assert_eq!(r.outcome, ToolOutcome::Success);
    let img = r.model.iter().find_map(|p| match p {
        ModelPart::Image { media_type, data } => Some((media_type.clone(), data.clone())),
        ModelPart::Text(_) => None,
    });
    let (media_type, data) = img.expect("an image part");
    assert_eq!(media_type, "image/png");
    assert_eq!(data, "iVBORwAAAAA=");
}

#[tokio::test]
async fn long_read_output_is_shortened() {
    let cx = TestCx::new();
    let text: String = (1..=5000).map(|i| format!("line number {i}\n")).collect();
    cx.write("long.txt", &text);
    let mut reg = ToolRegistry::with_builtins();
    reg.set_limits(ac_tools::OutputLimits {
        content_bytes: 1000,
        model_bytes: 500,
    });
    let r = reg
        .run("read", json!({"path": "long.txt", "limit": 5000}), &cx)
        .await;
    let ToolContent::Text(t) = &r.content[0] else {
        panic!()
    };
    assert!(t.truncated);
    assert!(t.text.len() < 1100);
    assert!(t.text.contains("bytes omitted"));
    let m = r.model_text();
    assert!(m.len() < 600);
    assert!(m.contains("line number 1\n"));
    assert!(m.contains("line number 5000"));
}

// ---- path escapes ----

#[tokio::test]
async fn dotdot_escape_is_refused() {
    let cx = TestCx::new();
    let r = run(&cx, "read", json!({"path": "../../etc/passwd"})).await;
    assert!(r.is_error());
    assert!(
        r.model_text().contains("outside the workspace"),
        "{}",
        r.model_text()
    );
    assert!(cx.asks()[0].outside_workspace);
}

#[tokio::test]
async fn absolute_escape_is_refused_for_write() {
    let cx = TestCx::new();
    let other = tempfile::tempdir().unwrap();
    let target = other.path().join("x.txt");
    let r = run(
        &cx,
        "write",
        json!({"path": target.to_str().unwrap(), "content": "hi"}),
    )
    .await;
    assert!(r.is_error());
    assert!(!target.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_escape_is_refused() {
    let cx = TestCx::new();
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(other.path(), cx.dir.path().join("link")).unwrap();
    let r = run(&cx, "read", json!({"path": "link/secret.txt"})).await;
    assert!(r.is_error());
    assert!(!r.model_text().contains("secret\n"));
    let r = run(
        &cx,
        "write",
        json!({"path": "link/new.txt", "content": "x"}),
    )
    .await;
    assert!(r.is_error());
    assert!(!other.path().join("new.txt").exists());
    let r = run(
        &cx,
        "edit",
        json!({"path": "link/secret.txt", "old_string": "secret", "new_string": "x"}),
    )
    .await;
    assert!(r.is_error());
    assert_eq!(
        std::fs::read_to_string(other.path().join("secret.txt")).unwrap(),
        "secret"
    );
}

/// A dangling symlink inside the workspace whose target is outside: writing
/// through it would create the target, so it counts as outside.
#[cfg(unix)]
#[tokio::test]
async fn dangling_symlink_escape_is_refused() {
    let cx = TestCx::new();
    let other = tempfile::tempdir().unwrap();
    let target = other.path().join("created.txt");
    std::os::unix::fs::symlink(&target, cx.dir.path().join("dangling")).unwrap();
    let r = run(&cx, "write", json!({"path": "dangling", "content": "x"})).await;
    assert!(r.is_error(), "{}", r.model_text());
    assert!(!target.exists());
    assert!(cx.asks()[0].outside_workspace);

    // A relative dangling link through a dangling directory link.
    std::os::unix::fs::symlink(other.path().join("d"), cx.dir.path().join("dlink")).unwrap();
    std::os::unix::fs::symlink("dlink/f.txt", cx.dir.path().join("rel")).unwrap();
    let r = run(&cx, "write", json!({"path": "rel", "content": "x"})).await;
    assert!(r.is_error(), "{}", r.model_text());
    assert!(!other.path().join("d").exists());

    // A symlink loop is an error, not a hang or an inside path.
    std::os::unix::fs::symlink("loop2", cx.dir.path().join("loop1")).unwrap();
    std::os::unix::fs::symlink("loop1", cx.dir.path().join("loop2")).unwrap();
    let r = run(&cx, "write", json!({"path": "loop1", "content": "x"})).await;
    assert!(r.is_error(), "{}", r.model_text());

    // A dangling link that stays inside is still inside.
    std::os::unix::fs::symlink("inside.txt", cx.dir.path().join("ok")).unwrap();
    let r = run(&cx, "write", json!({"path": "ok", "content": "y"})).await;
    assert!(!r.is_error(), "{}", r.model_text());
    assert_eq!(cx.read("inside.txt"), "y");
}

/// Reading or editing a FIFO would block a thread forever.
#[cfg(unix)]
#[tokio::test]
async fn special_files_are_refused() {
    let cx = TestCx::new();
    let fifo = cx.dir.path().join("fifo");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success());
    let r = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        run(&cx, "read", json!({"path": "fifo"})),
    )
    .await
    .expect("read of a FIFO hung");
    assert!(r.is_error(), "{}", r.model_text());
    let r = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        run(
            &cx,
            "edit",
            json!({"path": "fifo", "old_string": "a", "new_string": "b"}),
        ),
    )
    .await
    .expect("edit of a FIFO hung");
    assert!(r.is_error(), "{}", r.model_text());
    let r = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        run(&cx, "write", json!({"path": "fifo", "content": "x"})),
    )
    .await
    .expect("write to a FIFO hung");
    assert!(r.is_error(), "{}", r.model_text());
}

#[tokio::test]
async fn escape_is_allowed_when_permission_allows() {
    let cx = TestCx::with_policy(Policy::AllowAll);
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("x.txt"), "outside\n").unwrap();
    let path = other.path().join("x.txt");
    let r = run(&cx, "read", json!({"path": path.to_str().unwrap()})).await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    assert!(r.model_text().contains("outside"));
    assert!(cx.asks()[0].outside_workspace);
}

// ---- permission denied ----

#[tokio::test]
async fn permission_denied_is_an_error_result() {
    let cx = TestCx::with_policy(Policy::DenyAll);
    cx.write("a.txt", "x");
    let r = run(&cx, "read", json!({"path": "a.txt"})).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("Permission denied"));
    assert!(r.model_text().contains("test says no"));
    let r = run(&cx, "write", json!({"path": "a.txt", "content": "y"})).await;
    assert!(r.is_error());
    assert_eq!(cx.read("a.txt"), "x");
}

// ---- write ----

#[tokio::test]
async fn write_creates_file_and_parents() {
    let cx = TestCx::new();
    let r = run(
        &cx,
        "write",
        json!({"path": "a/b/c.txt", "content": "hello\n"}),
    )
    .await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    assert_eq!(cx.read("a/b/c.txt"), "hello\n");
    let d = diff(&r);
    assert_eq!(d.path, "a/b/c.txt");
    assert_eq!((d.added, d.removed), (1, 0));
    assert!(r.model_text().starts_with("Created"));
    assert_eq!(cx.asks()[0].action, Action::Edit);
}

#[tokio::test]
async fn write_overwrites_with_diff() {
    let cx = TestCx::new();
    cx.write("a.txt", "old\n");
    let r = run(&cx, "write", json!({"path": "a.txt", "content": "new\n"})).await;
    assert_eq!(cx.read("a.txt"), "new\n");
    let d = diff(&r);
    assert_eq!((d.added, d.removed), (1, 1));
    assert!(d.unified.contains("-old"));
    assert!(r.model_text().starts_with("Updated"));
}

#[tokio::test]
async fn write_to_directory_fails() {
    let cx = TestCx::new();
    cx.write("d/x", "");
    let r = run(&cx, "write", json!({"path": "d", "content": "x"})).await;
    assert!(r.is_error());
}

// ---- edit ----

#[tokio::test]
async fn edit_replaces_unique_text() {
    let cx = TestCx::new();
    cx.write("a.rs", "fn a() {}\nfn b() {}\n");
    let r = run(
        &cx,
        "edit",
        json!({"path": "a.rs", "old_string": "fn b() {}", "new_string": "fn c() {}"}),
    )
    .await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    assert_eq!(cx.read("a.rs"), "fn a() {}\nfn c() {}\n");
    let d = diff(&r);
    assert_eq!((d.added, d.removed), (1, 1));
    assert!(r.model_text().contains("+fn c() {}"));
    assert_eq!(r.locations[0].line, Some(2));
}

#[tokio::test]
async fn edit_missing_text_fails() {
    let cx = TestCx::new();
    cx.write("a.rs", "abc\n");
    let r = run(
        &cx,
        "edit",
        json!({"path": "a.rs", "old_string": "xyz", "new_string": "q"}),
    )
    .await;
    assert!(r.is_error());
    assert!(r.model_text().contains("not found"));
    assert_eq!(cx.read("a.rs"), "abc\n");
}

#[tokio::test]
async fn edit_ambiguous_text_fails_unless_replace_all() {
    let cx = TestCx::new();
    cx.write("a.rs", "x = 1\nx = 1\n");
    let input = json!({"path": "a.rs", "old_string": "x = 1", "new_string": "x = 2"});
    let r = run(&cx, "edit", input).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("appears 2 times"));
    assert_eq!(cx.read("a.rs"), "x = 1\nx = 1\n");
    let r = run(
        &cx,
        "edit",
        json!({"path": "a.rs", "old_string": "x = 1", "new_string": "x = 2", "replace_all": true}),
    )
    .await;
    assert_eq!(r.outcome, ToolOutcome::Success);
    assert_eq!(cx.read("a.rs"), "x = 2\nx = 2\n");
    assert!(r.model_text().contains("2 occurrences"));
}

#[tokio::test]
async fn edit_same_text_and_missing_file_fail() {
    let cx = TestCx::new();
    cx.write("a.rs", "abc");
    let r = run(
        &cx,
        "edit",
        json!({"path": "a.rs", "old_string": "abc", "new_string": "abc"}),
    )
    .await;
    assert!(r.is_error());
    let r = run(
        &cx,
        "edit",
        json!({"path": "none.rs", "old_string": "a", "new_string": "b"}),
    )
    .await;
    assert!(r.is_error());
}

// ---- glob ----

#[tokio::test]
async fn glob_finds_files_and_respects_gitignore() {
    let cx = TestCx::new();
    cx.write("src/a.rs", "");
    cx.write("src/sub/b.rs", "");
    cx.write("src/c.txt", "");
    cx.write("target/d.rs", "");
    cx.write(".gitignore", "target/\n");
    let r = run(&cx, "glob", json!({"pattern": "**/*.rs"})).await;
    assert_eq!(r.outcome, ToolOutcome::Success);
    assert_eq!(r.model_text(), "src/a.rs\nsrc/sub/b.rs");
    let r = run(&cx, "glob", json!({"pattern": "*.rs", "path": "src"})).await;
    assert_eq!(r.model_text(), "src/a.rs");
}

#[tokio::test]
async fn glob_no_match_and_bad_pattern() {
    let cx = TestCx::new();
    cx.write("a.txt", "");
    let r = run(&cx, "glob", json!({"pattern": "*.rs"})).await;
    assert_eq!(r.outcome, ToolOutcome::Success);
    assert!(r.model_text().contains("No files match"));
    let r = run(&cx, "glob", json!({"pattern": "a[b"})).await;
    assert!(r.is_error());
    let r = run(&cx, "glob", json!({"pattern": "*", "path": "a.txt"})).await;
    assert!(r.is_error());
}

#[tokio::test]
async fn glob_caps_results() {
    let cx = TestCx::new();
    for i in 0..20 {
        cx.write(&format!("f{i:02}.txt"), "");
    }
    let mut reg = ToolRegistry::new();
    reg.register(std::sync::Arc::new(ac_tools::builtin::GlobTool {
        max_results: 5,
    }))
    .unwrap();
    let r = reg.run("glob", json!({"pattern": "*.txt"}), &cx).await;
    let t = r.model_text();
    assert_eq!(t.lines().filter(|l| l.ends_with(".txt")).count(), 5);
    assert!(t.contains("first 5 matches"));
}

// ---- grep ----

#[tokio::test]
async fn grep_finds_lines_and_respects_ignore_files() {
    let cx = TestCx::new();
    cx.write("src/a.rs", "fn main() {\n    hello();\n}\n");
    cx.write("src/b.rs", "// HELLO there\n");
    cx.write("build/c.rs", "hello\n");
    cx.write(".ignore", "build/\n");
    let r = run(&cx, "grep", json!({"pattern": "hello"})).await;
    assert_eq!(r.model_text(), "src/a.rs:2:    hello();");
    let r = run(
        &cx,
        "grep",
        json!({"pattern": "hello", "case_insensitive": true, "files_only": true}),
    )
    .await;
    assert_eq!(r.model_text(), "src/a.rs\nsrc/b.rs");
    let r = run(&cx, "grep", json!({"pattern": "h.llo", "include": "*.txt"})).await;
    assert!(r.model_text().contains("No matches"));
}

#[tokio::test]
async fn grep_one_file_and_max_matches() {
    let cx = TestCx::new();
    cx.write("a.txt", "x1\nx2\nx3\n");
    let r = run(
        &cx,
        "grep",
        json!({"pattern": "x\\d", "path": "a.txt", "max_matches": 2}),
    )
    .await;
    let t = r.model_text();
    assert!(t.starts_with("a.txt:1:x1\na.txt:2:x2"), "{t}");
    assert!(t.contains("more matches not shown"));
}

#[tokio::test]
async fn grep_bad_regex_and_missing_path_fail() {
    let cx = TestCx::new();
    let r = run(&cx, "grep", json!({"pattern": "("})).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("Invalid regular expression"));
    let r = run(&cx, "grep", json!({"pattern": "a", "path": "nope"})).await;
    assert!(r.is_error());
}

#[tokio::test]
async fn grep_outside_workspace_is_refused() {
    let cx = TestCx::new();
    let r = run(&cx, "grep", json!({"pattern": "root", "path": "/etc"})).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("outside the workspace"));
}

// ---- read rules per file (security review SEC-B-4) ----

fn with_secrets() -> TestCx {
    let mut cx = TestCx::new();
    cx.read_denied = vec!["secrets".to_owned()];
    cx.write("secrets/prod.key", "PROD_SECRET=hunter2\n");
    cx.write("src/main.rs", "// SECRET handling\n");
    cx
}

#[tokio::test]
async fn grep_skips_files_the_read_rules_deny() {
    let cx = with_secrets();
    for input in [
        json!({"pattern": "SECRET"}),
        json!({"pattern": "."}),
        json!({"pattern": ".", "files_only": true}),
        json!({"pattern": "hunter2", "path": "."}),
    ] {
        let r = run(&cx, "grep", input.clone()).await;
        let t = r.model_text();
        assert!(
            !t.contains("PROD_SECRET") && !t.contains("prod.key"),
            "{input}: {t}"
        );
    }
    let t = run(&cx, "grep", json!({"pattern": "SECRET"}))
        .await
        .model_text();
    assert!(t.contains("src/main.rs:1:"), "{t}");
    // Naming the file or its directory is the read itself: denied.
    let r = run(&cx, "grep", json!({"pattern": ".", "path": "secrets"})).await;
    assert!(r.is_error());
}

#[tokio::test]
async fn glob_skips_files_the_read_rules_deny() {
    let cx = with_secrets();
    let t = run(&cx, "glob", json!({"pattern": "**/*"}))
        .await
        .model_text();
    assert!(!t.contains("prod.key"), "{t}");
    assert!(t.contains("src/main.rs"), "{t}");
}

#[tokio::test]
async fn edit_needs_the_read_rules_too() {
    let cx = with_secrets();
    let input = json!({"path": "secrets/prod.key", "old_string": "PROD", "new_string": "X"});
    let r = run(&cx, "edit", input).await;
    assert!(r.is_error());
    assert!(!r.model_text().contains("hunter2"), "{}", r.model_text());
    assert_eq!(cx.read("secrets/prod.key"), "PROD_SECRET=hunter2\n");
}

#[tokio::test]
async fn search_skips_git_directories_in_any_case() {
    let cx = TestCx::new();
    cx.write(".GIT/config", "token=abc\n");
    cx.write(".git/config", "token=abc\n");
    cx.write("a.txt", "token=abc\n");
    let t = run(&cx, "grep", json!({"pattern": "token"}))
        .await
        .model_text();
    assert_eq!(t.trim(), "a.txt:1:token=abc");
    let t = run(&cx, "glob", json!({"pattern": "**/*"}))
        .await
        .model_text();
    assert_eq!(t.trim(), "a.txt");
}
