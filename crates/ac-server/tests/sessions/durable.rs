//! Driver-local turn and request ids are stored, so forking at an older
//! turn, rewinding and answering a resumable request work after the
//! server restarts.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::common::wrap::Wrap;
use crate::common::*;
use ac_protocol::SessionId;
use ac_protocol::methods::{SessionGet, SessionGetParams};
use ac_protocol::model::{
    Liveness, OptionResolution, RequestStatus, Resolution, SessionStatus, TurnStatus,
};
use ac_server::config::AgentDefinition;
use ac_server::testing::{FakeWorkspace, TestServer};
use serde_json::json;

async fn server(path: &std::path::Path, wrap: &Arc<Wrap>, ws: &Arc<FakeWorkspace>) -> TestServer {
    let store = ac_store::Store::open(path).await.unwrap();
    TestServer::builder()
        .store(store)
        .driver("wrap", wrap.clone())
        .agent(AgentDefinition::new("w", "wrap", "W"))
        .workspace(ws.clone())
        .start()
        .await
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn fork_at_an_older_turn_and_rewind_work_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    // One driver instance across both servers: it keeps its own history,
    // as a real harness does.
    let wrap = Wrap::new("wrap");
    let ws = FakeWorkspace::new();
    let ts = server(&path, &wrap, &ws).await;
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "w").await;
    subscribe(&mut c, &s.id, None).await;
    let t1 = turn_completed(&run_turn(&mut c, &s.id, "alpha").await);
    let t2 = turn_completed(&run_turn(&mut c, &s.id, "beta").await);
    run_turn(&mut c, &s.id, "gamma").await;
    ts.server.shutdown().await;
    drop(c);
    drop(ts);

    let ts = server(&path, &wrap, &ws).await;
    let mut c = ts.client().await.unwrap();
    // Fork at the first turn (not the latest).
    let r = c
        .request(
            "session/fork",
            json!({"session_id": s.id, "turn_id": t1.id}),
        )
        .await
        .unwrap();
    let fork: SessionId = serde_json::from_value(r["session"]["id"].clone()).unwrap();
    subscribe(&mut c, &fork, None).await;
    let events = run_turn(&mut c, &fork, "script: history").await;
    let history = agent_texts(&events).join("\n");
    assert!(
        history.contains("alpha") && !history.contains("beta"),
        "{history}"
    );
    // The fork's copied turns keep their driver ids too: fork the fork at
    // its first turn after another restart.
    ts.server.shutdown().await;
    drop(c);
    drop(ts);
    let ts = server(&path, &wrap, &ws).await;
    let mut c = ts.client().await.unwrap();
    let SessionSubscribeResult::Snapshot(snap) = subscribe(&mut c, &fork, None).await else {
        panic!("a snapshot")
    };
    let first = snap.turns[0].id.clone();
    c.request(
        "session/fork",
        json!({"session_id": fork, "turn_id": first}),
    )
    .await
    .unwrap();

    // Rewind the original session to before its second turn.
    subscribe(&mut c, &s.id, None).await;
    let rv = c
        .request(
            "workspace/revert",
            json!({"session_id": s.id, "to_turn": t2.id}),
        )
        .await
        .unwrap();
    assert_eq!(rv["conversation_rewound"], true);
    assert_eq!(rv["rewound_turn_ids"].as_array().unwrap().len(), 2);
    let events = run_turn(&mut c, &s.id, "script: history").await;
    let history = agent_texts(&events).join("\n");
    assert!(
        history.contains("alpha") && !history.contains("beta") && !history.contains("gamma"),
        "{history}"
    );
}

use ac_protocol::sync::SessionSubscribeResult;

#[tokio::test(start_paused = true)]
async fn a_resumable_request_is_answered_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let wrap = Wrap::new("wrap");
    wrap.hooks.resumable.store(true, Ordering::SeqCst);
    let ws = FakeWorkspace::new();
    let ts = server(&path, &wrap, &ws).await;
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "w").await;
    subscribe(&mut c, &s.id, None).await;
    start(&mut c, &s.id, "script: permission").await;
    let req = opened_request(&c.until("request.opened").await.unwrap()).unwrap();
    assert_eq!(req.liveness, Liveness::Resumable);

    // "Restart": a new server on the same database file, as after a crash.
    let ts2 = server(&path, &wrap, &ws).await;
    let mut d = ts2.client().await.unwrap();
    let got = d
        .call::<SessionGet>(SessionGetParams {
            session_id: s.id.clone(),
        })
        .await
        .unwrap()
        .session;
    assert_eq!(got.status, SessionStatus::Waiting, "the request survived");
    let turns = ts2
        .server
        .store()
        .session_turns(s.id.clone())
        .await
        .unwrap();
    assert_eq!(turns[0].status, TurnStatus::Failed);

    wrap.hooks.accept_resolutions.store(true, Ordering::SeqCst);
    subscribe(&mut d, &s.id, None).await;
    let r = respond(
        &mut d,
        &s.id,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap();
    assert_eq!(r.status, RequestStatus::Resolved);
    // The driver got its own id for the request, read back from the store.
    let resolved = wrap.hooks.resolved.lock().unwrap().clone();
    assert_eq!(resolved.len(), 1);
    assert!(resolved[0].ends_with("perm"), "{resolved:?}");
    let got = d
        .call::<SessionGet>(SessionGetParams {
            session_id: s.id.clone(),
        })
        .await
        .unwrap()
        .session;
    assert_eq!(got.status, SessionStatus::Idle);
}
