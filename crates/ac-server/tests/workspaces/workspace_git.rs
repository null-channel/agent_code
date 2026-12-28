//! The real workspace service (git checkpoints) through the server API, on
//! temporary git repositories.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common::git::Repo;
use crate::common::*;
use ac_protocol::ErrorCode;
use ac_protocol::model::{Session, TurnStatus};
use ac_protocol::{SessionId, TurnId};
use ac_server::testing::TestClient;
use serde_json::json;

#[tokio::test(start_paused = true)]
async fn a_driver_that_rewinds_files_itself_is_checked_against_the_checkpoint() {
    let repo = Repo::new();
    let ts = repo
        .server()
        .mock_agent(
            "cf",
            json!({"capabilities": {"rewind": "conversation_and_files"}}),
        )
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "cf").await;
    subscribe(&mut c, &s.id, None).await;
    let t = turn_with(&mut c, &s.id, || repo.write("README.md", "edited\n")).await;
    // The mock rewinds only its conversation, so the files do not match the
    // checkpoint and the server restores them.
    let rv = c
        .request(
            "workspace/revert",
            json!({"session_id": s.id, "to_turn": t}),
        )
        .await
        .unwrap();
    assert_eq!(rv["conversation_rewound"], true);
    assert_eq!(rv["files"], json!(["README.md"]));
    assert_eq!(repo.read("README.md").unwrap(), "hello\n");
    // A turn that changed nothing: the files already match, nothing is
    // restored.
    let t2 = turn_with(&mut c, &s.id, || {}).await;
    let rv = c
        .request(
            "workspace/revert",
            json!({"session_id": s.id, "to_turn": t2}),
        )
        .await
        .unwrap();
    assert_eq!(rv["files"], json!([]));
}

/// Runs a turn during which `change` edits the working tree, as an agent
/// would. Returns the turn id.
async fn turn_with(c: &mut TestClient, sid: &SessionId, change: impl FnOnce()) -> TurnId {
    let tid = start(c, sid, "script: interrupt").await;
    change();
    c.request("turn/interrupt", json!({"session_id": sid}))
        .await
        .unwrap();
    c.until("turn.completed").await.unwrap();
    tid
}

async fn turn_of(c: &mut TestClient, sid: &SessionId, tid: &TurnId) -> ac_protocol::model::Turn {
    let r = subscribe(c, sid, None).await;
    let ac_protocol::sync::SessionSubscribeResult::Snapshot(s) = r else {
        panic!("expected a snapshot")
    };
    s.turns.into_iter().find(|t| t.id == *tid).unwrap()
}

fn code(e: &ac_server::testing::TestError) -> ErrorCode {
    e.rpc().expect("an rpc error").code
}

#[tokio::test(start_paused = true)]
async fn turns_take_checkpoints_and_diff_read_and_revert_work() {
    let repo = Repo::new();
    let ts = repo.server().start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let init = c
        .request(
            "initialize",
            json!({"protocol": 1, "client": {"name": "x", "version": "1", "kind": "cli"}}),
        )
        .await;
    assert!(init.is_err(), "a second initialize is refused");
    let s: Session = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let t1 = turn_with(&mut c, &s.id, || {
        repo.write("README.md", "hello\nworld\n");
        repo.write("src/new.rs", "fn main() {}\n");
    })
    .await;
    let turn = turn_of(&mut c, &s.id, &t1).await;
    assert_eq!(turn.status, TurnStatus::Interrupted);
    let cp = turn.checkpoint.clone().unwrap();
    assert!(cp.before.is_some() && cp.after.is_some());
    let changes = turn.usage.changes.unwrap();
    assert_eq!(changes.files, 2);
    assert_eq!(changes.added, 2);

    // Diff of the turn.
    let d = c
        .request(
            "workspace/diff",
            json!({"session_id": s.id, "from": t1, "to": t1}),
        )
        .await
        .unwrap();
    let paths: Vec<&str> = d["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, vec!["README.md", "src/new.rs"]);

    // A second turn changes the file again.
    let t2 = turn_with(&mut c, &s.id, || repo.write("README.md", "changed\n")).await;
    // Reading at the first turn shows the file as it was after it.
    let r = c
        .request(
            "fs/read",
            json!({"session_id": s.id, "path": "README.md", "at": t1}),
        )
        .await
        .unwrap();
    assert_eq!(r["content"], "hello\nworld\n");
    let now = c
        .request("fs/read", json!({"session_id": s.id, "path": "README.md"}))
        .await
        .unwrap();
    assert_eq!(now["content"], "changed\n");

    // Files-only revert to before the second turn.
    let rv = c
        .request(
            "workspace/revert",
            json!({"session_id": s.id, "to_turn": t2, "files_only": true}),
        )
        .await
        .unwrap();
    assert_eq!(rv["files"], json!(["README.md"]));
    assert_eq!(rv["conversation_rewound"], false);
    assert_eq!(repo.read("README.md").unwrap(), "hello\nworld\n");

    // A conversation rewind to before the first turn restores files too.
    let rv = c
        .request(
            "workspace/revert",
            json!({"session_id": s.id, "to_turn": t1}),
        )
        .await
        .unwrap();
    assert_eq!(rv["conversation_rewound"], true);
    assert_eq!(rv["files"], json!(["README.md", "src/new.rs"]));
    assert_eq!(repo.read("README.md").unwrap(), "hello\n");
    assert!(repo.read("src/new.rs").is_none());
    // The user's branch was never touched.
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[tokio::test(start_paused = true)]
async fn fs_methods_are_scoped_and_refuse_escapes_and_the_git_directory() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub fn needle() {}\n");
    let ts = repo.server().start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let pid = ts.project.id.clone();
    let list = c
        .request("fs/list", json!({"project_id": pid, "path": ""}))
        .await
        .unwrap();
    let names: Vec<&str> = list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"README.md") && names.contains(&"src"));
    assert!(!names.contains(&".git"));
    let found = c
        .request(
            "fs/search",
            json!({"project_id": pid, "query": "needle", "kind": "content"}),
        )
        .await
        .unwrap();
    assert_eq!(found["matches"][0]["path"], "src/lib.rs");
    let files = c
        .request(
            "fs/search",
            json!({"project_id": pid, "query": "lib", "kind": "files"}),
        )
        .await
        .unwrap();
    assert_eq!(files["matches"][0]["path"], "src/lib.rs");

    for bad in [
        "../outside.txt",
        "/etc/passwd",
        ".git/config",
        "src/../../x",
    ] {
        let e = c
            .request("fs/read", json!({"project_id": pid, "path": bad}))
            .await
            .unwrap_err();
        assert_eq!(code(&e), ErrorCode::INVALID_PARAMS, "{bad}");
    }
    let e = c
        .request("fs/list", json!({"project_id": pid, "path": ".git"}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::INVALID_PARAMS);
}

#[tokio::test(start_paused = true)]
async fn a_worktree_session_lives_under_the_data_directory_until_deleted() {
    let repo = Repo::new();
    let ts = repo.server().start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let r = c
        .request(
            "session/create",
            json!({"project_id": ts.project.id, "agent_id": "mock", "workspace": {"mode": "worktree"}}),
        )
        .await
        .unwrap();
    let s: Session = serde_json::from_value(r["session"].clone()).unwrap();
    subscribe(&mut c, &s.id, None).await;
    let path = std::path::PathBuf::from(s.workspace.path().unwrap());
    assert!(path.starts_with(repo.data.join("worktrees")), "{path:?}");
    assert!(path.join("README.md").exists());
    // A turn in the worktree takes checkpoints there.
    let t = turn_with(&mut c, &s.id, || {
        std::fs::write(path.join("README.md"), "in the worktree\n").unwrap();
    })
    .await;
    let turn = turn_of(&mut c, &s.id, &t).await;
    assert_eq!(turn.usage.changes.unwrap().files, 1);
    // The project's own checkout is untouched.
    assert_eq!(repo.read("README.md").unwrap(), "hello\n");
    let listed = c
        .request("fs/read", json!({"session_id": s.id, "path": "README.md"}))
        .await
        .unwrap();
    assert_eq!(listed["content"], "in the worktree\n");
    // Commit the work so the worktree is clean, then delete the session.
    let out = std::process::Command::new("git")
        .current_dir(&path)
        .envs(repo.git.env.iter().map(|(k, v)| (k, v)))
        .args(["commit", "-qam", "work"])
        .output()
        .unwrap();
    assert!(out.status.success());
    c.request("session/delete", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert!(!path.exists(), "the worktree was removed");
}

#[tokio::test(start_paused = true)]
async fn a_project_that_is_not_a_git_repository_runs_without_checkpoints() {
    let repo = Repo::plain();
    repo.write("notes.txt", "plain\n");
    let ts = repo.server().start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    // project/add reports it is not a git repository.
    let added = c
        .request("project/add", json!({"root": repo.root}))
        .await
        .unwrap();
    assert_eq!(added["project"]["git"], false);
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let events = run_turn(&mut c, &s.id, "hello").await;
    let turn = turn_completed(&events);
    assert_eq!(turn.status, TurnStatus::Completed);
    assert!(turn.checkpoint.is_none());
    assert!(turn.usage.changes.is_none());
    let e = c
        .request("workspace/diff", json!({"session_id": s.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::UNSUPPORTED);
    let e = c
        .request(
            "workspace/revert",
            json!({"session_id": s.id, "to_turn": turn.id, "files_only": true}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::UNSUPPORTED);
    let r = c
        .request("fs/read", json!({"session_id": s.id, "path": "notes.txt"}))
        .await
        .unwrap();
    assert_eq!(r["content"], "plain\n");
    // A worktree cannot be made here.
    let e = c
        .request(
            "session/create",
            json!({"project_id": ts.project.id, "agent_id": "mock", "workspace": {"mode": "worktree"}}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::UNSUPPORTED);
}

#[tokio::test(start_paused = true)]
async fn fs_read_and_diff_results_are_bounded() {
    let repo = Repo::new();
    let limits = ac_server::Limits {
        result_bytes: 4096,
        ..ac_server::Limits::default()
    };
    let ts = repo.server().limits(limits).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let big: String = (0..2000).map(|i| format!("line {i}\n")).collect();
    let t = turn_with(&mut c, &s.id, || {
        repo.write("a.txt", &big);
        repo.write("b.txt", &big);
    })
    .await;
    let r = c
        .request("fs/read", json!({"session_id": s.id, "path": "a.txt"}))
        .await
        .unwrap();
    assert_eq!(r["truncated"], true);
    assert!(r["content"].as_str().unwrap().len() <= 4096);
    let d = c
        .request(
            "workspace/diff",
            json!({"session_id": s.id, "from": t, "to": t}),
        )
        .await
        .unwrap();
    let files = d["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "every file is listed");
    let total: usize = files
        .iter()
        .map(|f| f["unified"].as_str().unwrap().len())
        .sum();
    assert!(total <= 8192, "{total}");
    assert_eq!(files[1]["added"], 2000, "counts are kept: {:?}", files[1]);
}

#[tokio::test(start_paused = true)]
async fn branch_review_separates_a_checkout_from_committed_and_uncommitted_work() {
    let repo = Repo::new();
    let base = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    repo.git(&["switch", "-c", "stale"]);
    repo.write("unrelated", "old\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "stale"]);
    let ts = repo.server().start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let t = turn_with(&mut c, &s.id, || {
        repo.git(&["switch", "-c", "feature", "main"]);
        repo.write("committed", "one\n");
        repo.git(&["add", "."]);
        repo.git(&["commit", "-m", "scoped"]);
        repo.write("untracked", "two\n");
    })
    .await;
    // The default branch advancing should not show its new files as deletions.
    repo.git(&["update-ref", "refs/remotes/origin/trunk", "stale"]);
    repo.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/trunk",
    ]);
    let whole = c
        .request("workspace/diff", json!({"session_id":s.id}))
        .await
        .unwrap();
    assert_eq!(whole["files"].as_array().unwrap().len(), 3);
    assert!(whole.get("branch_switch").is_none());
    let all = c
        .request(
            "workspace/diff",
            json!({"session_id":s.id, "comparison":"workspace"}),
        )
        .await
        .unwrap();
    assert_eq!(all["files"], whole["files"]);
    assert_eq!(all["branch_switch"]["comparison"], "workspace");
    let branch = c
        .request(
            "workspace/diff",
            json!({"session_id":s.id, "comparison":"branch"}),
        )
        .await
        .unwrap();
    assert_eq!(
        branch["branch_switch"],
        json!({
            "from":"stale", "to":"feature", "base_ref":"origin/trunk", "merge_base":base, "comparison":"branch"
        })
    );
    assert_eq!(branch["files"].as_array().unwrap().len(), 2);
    assert_eq!(branch["files"][0]["path"], "committed");
    assert_eq!(branch["files"][1]["path"], "untracked");
    repo.git(&["switch", "stale"]);
    let historical = c
        .request(
            "workspace/diff",
            json!({
                "session_id": s.id, "from": t, "to": t,
                "comparison": "branch", "paths": ["committed"]
            }),
        )
        .await
        .unwrap();
    assert_eq!(historical["files"], json!([branch["files"][0]]));
    assert_eq!(historical["branch_switch"], branch["branch_switch"]);
    let same = c
        .request(
            "workspace/diff",
            json!({"session_id":s.id, "comparison":"branch"}),
        )
        .await
        .unwrap();
    assert!(same.get("branch_switch").is_none());
    assert_eq!(same["files"][0]["path"], "untracked");
}

#[tokio::test(start_paused = true)]
async fn revert_across_branches_restores_the_full_preview_and_leaves_head_alone() {
    let repo = Repo::new();
    repo.git(&["switch", "-c", "old"]);
    repo.write("old-file", "original\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "old branch"]);
    let ts = repo.server().start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let turn = turn_with(&mut c, &s.id, || {
        repo.git(&["switch", "-c", "work", "main"]);
        repo.write("new-file", "new\n");
    })
    .await;
    let preview = c
        .request(
            "workspace/diff",
            json!({"session_id": s.id, "from": turn, "comparison": "workspace"}),
        )
        .await
        .unwrap();
    assert_eq!(preview["branch_switch"]["from"], "old");
    assert_eq!(preview["branch_switch"]["to"], "work");
    assert_eq!(preview["files"].as_array().unwrap().len(), 2);
    let result = c
        .request(
            "workspace/revert",
            json!({"session_id": s.id, "to_turn": turn, "files_only": true}),
        )
        .await
        .unwrap();
    assert_eq!(result["files"], json!(["new-file", "old-file"]));
    assert_eq!(repo.read("new-file"), None);
    assert_eq!(repo.read("old-file").as_deref(), Some("original\n"));
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "work");
}
