#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::atomic::Ordering;

use ac_protocol::ErrorCode;
use ac_protocol::events::EventPayload;
use ac_protocol::model::{PermissionMode, Session};
use ac_protocol::sync::SessionSubscribeResult;
use ac_server::config::AgentDefinition;
use ac_server::testing::{TestClient, TestServer};
use serde_json::{Value, json};

use crate::common::git::Repo;
use crate::common::wrap::Wrap;
use crate::common::*;

async fn params(c: &mut TestClient, s: &Session, target: &Repo) -> Value {
    let added = c
        .request("project/add", json!({"root": target.root}))
        .await
        .unwrap();
    json!({"session_id":s.id,"from_project_id":s.project_id,"project_id":added["project"]["id"]})
}

#[tokio::test(start_paused = true)]
async fn worktree_move_keeps_history_and_isolates_files_and_checkpoints() {
    let source = Repo::new();
    let target = Repo::new();
    target.write("target.txt", "destination");
    target.git(&["add", "."]);
    target.git(&["commit", "-qm", "destination"]);
    let ts = source.server().start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let made = c
        .request(
            "session/create",
            json!({
                "project_id":ts.project.id, "agent_id":"mock", "title":"Explore",
                "workspace":{"mode":"worktree"}, "config":{"permission_mode":"auto"}
            }),
        )
        .await
        .unwrap();
    let s: Session = serde_json::from_value(made["session"].clone()).unwrap();
    let old = Path::new(s.workspace.path().unwrap());
    std::fs::write(old.join("uncommitted"), "keep").unwrap();
    let p = params(&mut c, &s, &target).await;
    subscribe(&mut c, &s.id, None).await;
    let turn = turn_completed(&run_turn(&mut c, &s.id, "remember this").await);
    assert!(turn.checkpoint.is_some());
    let SessionSubscribeResult::Snapshot(before) = subscribe(&mut c, &s.id, None).await else {
        panic!()
    };
    c.request(
        "session/set_config",
        json!({"session_id":s.id, "key":"auto_push", "value":true}),
    )
    .await
    .unwrap();
    let mut other = ts.client().await.unwrap();
    other.request("server/subscribe", json!({})).await.unwrap();
    let response = other.request("session/move", p.clone()).await.unwrap();
    let moved: Session = serde_json::from_value(response["session"].clone()).unwrap();
    assert_eq!(moved.id, s.id);
    assert_eq!(moved.title, s.title);
    assert_eq!(moved.config.permission_mode, Some(PermissionMode::Ask));
    assert_ne!(moved.config.auto_push, Some(true));
    assert_eq!(moved.project_id.as_str(), p["project_id"]);
    assert_eq!(moved.usage, before.session.usage);
    assert_eq!(
        ts.server.store().session(s.id.clone()).await.unwrap(),
        Some(moved.clone())
    );
    let new = Path::new(moved.workspace.path().unwrap());
    assert_ne!(new, target.root);
    assert_eq!(
        std::fs::read_to_string(new.join("target.txt")).unwrap(),
        "destination"
    );
    assert!(!new.join("uncommitted").exists());
    assert_eq!(
        std::fs::read_to_string(old.join("uncommitted")).unwrap(),
        "keep"
    );
    let changed = other.until("session.changed").await.unwrap();
    assert!(
        matches!(&changed.last().unwrap().payload, EventPayload::SessionChanged(d)
        if d.session.project_id == moved.project_id)
    );
    c.until("sync.lost").await.unwrap();
    let SessionSubscribeResult::Snapshot(after) =
        subscribe(&mut c, &s.id, Some(before.last_seq)).await
    else {
        panic!("replaying a workspace patch would keep the old project and checkpoints");
    };
    assert_eq!(after.session, moved);
    assert_eq!(after.items, before.items);
    assert_eq!(after.turns[0].id, turn.id);
    assert!(after.turns[0].checkpoint.is_none());
    let e = c
        .request(
            "workspace/revert",
            json!({"session_id": s.id, "to_turn":turn.id, "files_only":true}),
        )
        .await
        .unwrap_err();
    assert_eq!(e.rpc().unwrap().code, ErrorCode::UNSUPPORTED);
    let events = run_turn(&mut c, &s.id, "script: history").await;
    assert!(agent_texts(&events).join(" ").contains("remember this"));
    assert_eq!(turn_completed(&events).index, 1);
    std::fs::write(new.join("new.txt"), "edit").unwrap();
    let diff = c
        .request("workspace/diff", json!({"session_id":s.id}))
        .await
        .unwrap();
    assert_eq!(diff["files"][0]["path"], "new.txt");
    let e = c.request("session/move", p).await.unwrap_err();
    assert_eq!(e.rpc().unwrap().code, ErrorCode::CONFLICT);
}

#[tokio::test(start_paused = true)]
async fn failed_resume_keeps_original_session_and_can_be_retried_in_place() {
    let target = Repo::plain();
    let wrap = Wrap::new("wrap");
    let ts = TestServer::builder()
        .driver("wrap", wrap.clone())
        .agent(AgentDefinition::new("w", "wrap", "Wrapped"))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "w").await;
    let p = params(&mut c, &s, &target).await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "keep me").await;
    let before = ts.server.store().session(s.id.clone()).await.unwrap();
    wrap.hooks.fail_next_open.store(true, Ordering::SeqCst);
    c.request("session/move", p.clone()).await.unwrap_err();
    assert_eq!(
        ts.server.store().session(s.id.clone()).await.unwrap(),
        before
    );
    let events = run_turn(&mut c, &s.id, "script: history").await;
    assert!(agent_texts(&events).join(" ").contains("keep me"));
    let moved = c.request("session/move", p).await.unwrap();
    assert_eq!(
        moved["session"]["workspace"],
        json!({"mode":"in_place","path":target.root})
    );
}

#[tokio::test(start_paused = true)]
async fn refuses_questions_missing_projects_and_busy_sessions() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    let target = Repo::plain();
    let p = params(&mut c, &s, &target).await;
    for (id, code) in [
        ("prj_questions", ErrorCode::UNSUPPORTED),
        ("prj_missing", ErrorCode::NOT_FOUND),
    ] {
        let mut invalid = p.clone();
        invalid["project_id"] = json!(id);
        let e = c.request("session/move", invalid).await.unwrap_err();
        assert_eq!(e.rpc().unwrap().code, code);
    }
    subscribe(&mut c, &s.id, None).await;
    start(&mut c, &s.id, "script: permission").await;
    c.until("request.opened").await.unwrap();
    let e = c.request("session/move", p).await.unwrap_err();
    assert_eq!(e.rpc().unwrap().code, ErrorCode::CONFLICT);
    let current = ts.server.store().session(s.id).await.unwrap().unwrap();
    assert_eq!(current.project_id, s.project_id);
}

#[tokio::test(start_paused = true)]
async fn an_agent_without_resume_cannot_silently_start_over() {
    let ts = TestServer::builder()
        .mock_agent("fresh", json!({"capabilities":{"resume":false}}))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "fresh").await;
    let target = Repo::plain();
    let p = params(&mut c, &s, &target).await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "keep me").await;
    let e = c.request("session/move", p).await.unwrap_err();
    assert_eq!(e.rpc().unwrap().code, ErrorCode::INVALID_STATE);
    let events = run_turn(&mut c, &s.id, "script: history").await;
    assert!(agent_texts(&events).join(" ").contains("keep me"));
}
