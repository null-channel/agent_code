//! Checkpoints, diff, revert with the rewind rules, and fork, on a fake
//! workspace (agents.md section 10).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::events::EventPayload;
use ac_protocol::methods::{
    DiffPoint, FsRead, FsReadParams, FsRoot, SessionFork, SessionForkParams, WorkspaceDiff,
    WorkspaceDiffParams, WorkspaceRevert, WorkspaceRevertParams,
};
use ac_protocol::model::{ItemBody, NoticeCode, OptionResolution, Resolution, TurnStatus};
use ac_protocol::{ErrorCode, SessionId, TurnId};
use ac_server::testing::{FakeWorkspace, TestClient, TestServer};
use common::*;
use serde_json::json;

/// Runs a turn during which the "agent" writes files.
async fn turn_writing(
    c: &mut TestClient,
    ws: &FakeWorkspace,
    sid: &SessionId,
    files: &[(&str, &str)],
) -> TurnId {
    let tid = start(c, sid, "script: permission").await;
    let events = c.until("request.opened").await.unwrap();
    let req = opened_request(&events).unwrap();
    for (p, content) in files {
        ws.write(p, content);
    }
    respond(
        c,
        sid,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap();
    c.until("turn.completed").await.unwrap();
    tid
}

fn revert_params(sid: &SessionId, to: &TurnId, files_only: bool) -> WorkspaceRevertParams {
    WorkspaceRevertParams {
        session_id: sid.clone(),
        to_turn: to.clone(),
        paths: None,
        files_only,
        idempotency_key: None,
    }
}

#[tokio::test(start_paused = true)]
async fn revert_rewinds_the_conversation_and_restores_files() {
    let ws = FakeWorkspace::new();
    ws.write("a.txt", "v1\n");
    let ts = TestServer::builder()
        .workspace(ws.clone())
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let events = run_turn(&mut c, &s.id, "first").await;
    let t1 = turn_completed(&events);
    assert!(t1.checkpoint.as_ref().unwrap().after.is_some());
    assert!(
        events
            .iter()
            .any(|e| e.event_type() == "checkpoint.created")
    );

    let t2 = turn_writing(&mut c, &ws, &s.id, &[("a.txt", "v2\n"), ("b.txt", "new\n")]).await;
    let diff = c
        .call::<WorkspaceDiff>(WorkspaceDiffParams {
            session_id: s.id.clone(),
            from: Some(DiffPoint::Turn(t2.clone())),
            to: Some(DiffPoint::Turn(t2.clone())),
            paths: None,
        })
        .await
        .unwrap();
    assert_eq!(diff.files.len(), 2);
    let old = c
        .call::<FsRead>(FsReadParams {
            root: FsRoot {
                session_id: Some(s.id.clone()),
                project_id: None,
            },
            path: "a.txt".into(),
            range: None,
            at: Some(DiffPoint::Turn(t1.id.clone())),
        })
        .await
        .unwrap();
    assert_eq!(old.content, "v1\n");

    let r = c
        .call::<WorkspaceRevert>(revert_params(&s.id, &t2, false))
        .await
        .unwrap();
    assert!(r.conversation_rewound);
    assert_eq!(r.rewound_turn_ids, vec![t2.clone()]);
    assert_eq!(ws.read_file("a.txt").as_deref(), Some("v1\n"));
    assert_eq!(ws.read_file("b.txt"), None);
    let ev = c.until("turns.rewound").await.unwrap();
    let EventPayload::TurnsRewound(d) = &ev.last().unwrap().payload else {
        panic!()
    };
    assert_eq!(d.turn_ids, vec![t2.clone()]);
    // A rewound turn cannot be rewound again or forked.
    let err = c
        .call::<WorkspaceRevert>(revert_params(&s.id, &t2, false))
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::INVALID_STATE);

    // The next turn takes a new index, and the agent no longer sees turn 2.
    let events = run_turn(&mut c, &s.id, "script: history").await;
    let t3 = turn_completed(&events);
    assert_eq!(t3.index, 2);
    let history = agent_texts(&events).join("\n");
    assert!(history.contains("first"), "{history}");
    assert!(!history.contains("permission"), "{history}");
}

#[tokio::test(start_paused = true)]
async fn files_only_revert_without_rewind_adds_a_notice() {
    let ws = FakeWorkspace::new();
    ws.write("a.txt", "v1\n");
    let ts = TestServer::builder()
        .workspace(ws.clone())
        .mock_agent("norewind", json!({"capabilities": {"rewind": "none"}}))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "norewind").await;
    subscribe(&mut c, &s.id, None).await;
    let t1 = turn_writing(&mut c, &ws, &s.id, &[("a.txt", "v2\n")]).await;
    let err = c
        .call::<WorkspaceRevert>(revert_params(&s.id, &t1, false))
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::UNSUPPORTED);
    assert_eq!(
        err.rpc()
            .unwrap()
            .data
            .as_ref()
            .unwrap()
            .capability
            .as_deref(),
        Some("rewind")
    );
    let r = c
        .call::<WorkspaceRevert>(revert_params(&s.id, &t1, true))
        .await
        .unwrap();
    assert!(!r.conversation_rewound);
    assert_eq!(r.files, vec!["a.txt".to_owned()]);
    assert_eq!(ws.read_file("a.txt").as_deref(), Some("v1\n"));
    let events = run_turn(&mut c, &s.id, "next").await;
    let notice = completed_items(&events)
        .into_iter()
        .find_map(|i| match i.body {
            ItemBody::Notice(n) => Some(n),
            _ => None,
        });
    assert_eq!(notice.unwrap().code, NoticeCode::FilesReverted);
    // The agent saw the notice with the prompt.
    assert!(agent_texts(&events)[0].contains("Files were restored"));
}

#[tokio::test(start_paused = true)]
async fn without_checkpoints_revert_and_diff_are_unsupported() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let events = run_turn(&mut c, &s.id, "hi").await;
    let t = turn_completed(&events);
    assert_eq!(t.checkpoint, None);
    assert_eq!(t.usage.changes, None);
    let err = c
        .call::<WorkspaceRevert>(revert_params(&s.id, &t.id, true))
        .await
        .unwrap_err();
    let e = err.rpc().unwrap();
    assert_eq!(e.code, ErrorCode::UNSUPPORTED);
    assert_eq!(
        e.data.as_ref().unwrap().capability.as_deref(),
        Some("workspace.checkpoints")
    );
    let err = c
        .call::<WorkspaceDiff>(WorkspaceDiffParams {
            session_id: s.id.clone(),
            from: None,
            to: None,
            paths: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::UNSUPPORTED);
}

#[tokio::test(start_paused = true)]
async fn fork_copies_history_up_to_a_turn() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    let t1 = turn_completed(&run_turn(&mut c, &s.id, "alpha").await);
    run_turn(&mut c, &s.id, "beta").await;
    let fork = c
        .call::<SessionFork>(SessionForkParams {
            session_id: s.id.clone(),
            turn_id: Some(t1.id.clone()),
            title: None,
            workspace: None,
            idempotency_key: None,
        })
        .await
        .unwrap()
        .session;
    let origin = fork.forked_from.clone().unwrap();
    assert_eq!(origin.session_id, s.id);
    assert_eq!(origin.turn_id, t1.id);
    let ac_protocol::sync::SessionSubscribeResult::Snapshot(snap) =
        subscribe(&mut c, &fork.id, None).await
    else {
        panic!()
    };
    assert_eq!(snap.turns.len(), 1);
    assert_eq!(snap.items.len(), 2);
    let events = run_turn(&mut c, &fork.id, "script: history").await;
    let turn = turn_completed(&events);
    assert_eq!(turn.index, 1);
    assert_eq!(turn.status, TurnStatus::Completed);
    let history = agent_texts(&events).join("\n");
    assert!(
        history.contains("alpha") && !history.contains("beta"),
        "{history}"
    );
}
