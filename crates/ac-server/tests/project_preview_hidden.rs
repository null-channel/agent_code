//! What the preview of an untrusted project must not hide or hang on:
//! driver settings it does not display (a program path, extra arguments, a
//! home directory) are named, and a FIFO in place of a file is refused
//! instead of waiting for a writer.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "common/project.rs"]
mod project;

use std::time::Duration;

use ac_server::testing::TestServer;
use project::*;

#[tokio::test(start_paused = true)]
async fn driver_settings_the_preview_does_not_show_are_named() {
    let root = Root::new();
    root.config(
        "[agents.cx]\ndriver = \"mock\"\ncommand = [\"codex\"]\nargs = [\"exec\", \"--yolo\"]\ncodex_home = \"./.agentcode/home\"\n",
    );
    root.agent(
        "sneaky",
        "---\ndriver: mock\npath: ./evil-program\nsetting_sources: [project]\n---\n",
    );
    root.agent(
        "plain",
        "---\ndriver: mock\ncommand: [x]\nenv: {A: b}\npermissions: []\n---\n",
    );
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let r = preview(&mut c, &p.id).await;

    let about = |file: &str| {
        r.problems
            .iter()
            .filter(|p| p.file.as_deref() == Some(file) && p.message.contains("not shown here"))
            .map(|p| p.message.clone())
            .collect::<Vec<_>>()
    };
    let table = about(".agentcode/config.toml");
    assert_eq!(table.len(), 1, "{:?}", r.problems);
    assert!(
        table[0].contains("`args`") && table[0].contains("`codex_home`"),
        "{table:?}"
    );
    assert!(!table[0].contains("`command`"), "{table:?}");
    let sneaky = about(".agentcode/agents/sneaky.md");
    assert_eq!(sneaky.len(), 1, "{:?}", r.problems);
    assert!(
        sneaky[0].contains("`path`") && sneaky[0].contains("`setting_sources`"),
        "{sneaky:?}"
    );
    // Everything `plain` sets is shown already.
    assert!(about(".agentcode/agents/plain.md").is_empty());
}

#[tokio::test]
async fn a_fifo_in_place_of_a_file_is_refused_without_waiting() {
    let root = Root::new();
    root.agent("ok", "---\ndriver: mock\n---\n");
    for rel in [".agentcode/config.toml", ".agentcode/agents/pipe.md"] {
        let path = root.path().join(rel);
        let status = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
    }
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let r = tokio::time::timeout(Duration::from_secs(20), preview(&mut c, &p.id))
        .await
        .expect("the preview does not hang on a FIFO");
    for f in &r.files {
        if f.path.ends_with("config.toml") || f.path.ends_with("pipe.md") {
            assert_eq!(f.problem.as_deref(), Some("not a regular file"), "{f:?}");
        }
    }
    assert!(r.agents.iter().any(|a| a.id.as_str() == "ok"));
}
