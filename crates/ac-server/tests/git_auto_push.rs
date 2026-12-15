//! `auto_push`: the server's own setting, never passed to a driver, kept
//! across what a driver reports and a restart, and a push after each turn
//! that completed with something to push.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

mod common;
mod git_common;

use std::sync::Arc;

use ac_protocol::ErrorCode;
use ac_protocol::SessionId;
use ac_server::config::AgentDefinition;
use ac_server::testing::{TestClient, TestServer};
use ac_store::Store;
use common::*;
use git_common::recorder::Recorder;
use git_common::{Remote, stored};
use serde_json::{Value, json};

async fn server(r: &Remote, rec: &Arc<Recorder>, store: Option<Store>) -> TestServer {
    let mut b = r
        .server(r.limits(None))
        .driver("rec", rec.clone())
        .agent(AgentDefinition::new("rec", "rec", "Rec"));
    if let Some(s) = store {
        b = b.store(s);
    }
    b.start().await.unwrap()
}

async fn new_session(ts: &TestServer, c: &mut TestClient, auto: bool) -> SessionId {
    let s = c
        .request(
            "session/create",
            json!({
                "project_id": ts.project.id,
                "agent_id": "rec",
                "title": "Auto work",
                "config": {"auto_push": auto},
            }),
        )
        .await
        .unwrap()["session"]
        .clone();
    assert_eq!(s["config"]["auto_push"], auto);
    serde_json::from_value(s["id"].clone()).unwrap()
}

async fn config(c: &mut TestClient, sid: &SessionId) -> Value {
    c.request("session/get", json!({"session_id": sid}))
        .await
        .unwrap()["session"]["config"]
        .clone()
}

/// The data of the next `workspace.pushed`.
async fn next_push(c: &mut TestClient) -> Value {
    let events = c.until("workspace.pushed").await.unwrap();
    serde_json::to_value(events.last().unwrap()).unwrap()["data"].clone()
}

fn no_driver_saw_it(rec: &Recorder) {
    for c in rec.seen.opened.lock().unwrap().iter() {
        assert_eq!(c.auto_push, None, "a driver was opened with {c:?}");
    }
    assert!(
        !rec.seen
            .keys
            .lock()
            .unwrap()
            .iter()
            .any(|k| k == "auto_push"),
        "a driver was given auto_push"
    );
}

#[tokio::test(start_paused = true)]
async fn auto_push_is_the_servers_and_pushes_after_turns() {
    let r = Remote::new();
    let rec = Recorder::new("rec");
    let ts = server(&r, &rec, None).await;
    let mut c = ts.client().await.unwrap();
    let sid = new_session(&ts, &mut c, false).await;
    subscribe(&mut c, &sid, None).await;

    // set_config: a boolean only; the driver never hears of it.
    let e = c
        .request(
            "session/set_config",
            json!({"session_id": sid, "key": "auto_push", "value": "yes"}),
        )
        .await
        .unwrap_err();
    assert_eq!(e.rpc().unwrap().code, ErrorCode::INVALID_PARAMS);
    let set = c
        .request(
            "session/set_config",
            json!({"session_id": sid, "key": "auto_push", "value": true}),
        )
        .await
        .unwrap();
    assert_eq!(set["effect"], "immediate");
    assert_eq!(set["config"]["auto_push"], true);

    // A driver reporting its configuration does not drop it.
    run_turn(&mut c, &sid, "script: config_change").await;
    assert_eq!(config(&mut c, &sid).await["auto_push"], true);

    // A turn that left changes: committed with the title and pushed.
    r.repo.write("auto.txt", "auto\n");
    run_turn(&mut c, &sid, "hello").await;
    let ev = next_push(&mut c).await;
    assert_eq!(ev["automatic"], true);
    assert_eq!(ev["pushed"], true);
    assert!(!stored(&ts, &sid).await.archived);
    let commit = ev["commit"].as_str().unwrap().to_owned();
    assert_eq!(r.remote_head("main").unwrap(), commit);
    assert_eq!(
        r.git_in(&r.repo.root, &["log", "-1", "--format=%s"]).trim(),
        "Auto work"
    );

    // A turn that left nothing: no push. (The next event is the asked-for
    // one.)
    run_turn(&mut c, &sid, "nothing").await;
    c.request("workspace/push", json!({"session_id": sid}))
        .await
        .unwrap();
    let ev = next_push(&mut c).await;
    assert_eq!(ev.get("automatic"), None);

    // A push that fails is reported in the event.
    r.commit_elsewhere("far.txt");
    r.git_in(&r.repo.root, &["fetch", "-q", "origin"]);
    r.repo.write("late.txt", "late\n");
    run_turn(&mut c, &sid, "more").await;
    let ev = next_push(&mut c).await;
    assert_eq!(ev["automatic"], true);
    assert_eq!(ev["pushed"], false);
    assert!(ev["error"].as_str().unwrap().contains("lacks"), "{ev}");

    // Off again.
    c.request(
        "session/set_config",
        json!({"session_id": sid, "key": "auto_push", "value": false}),
    )
    .await
    .unwrap();
    assert_eq!(config(&mut c, &sid).await["auto_push"], false);
    no_driver_saw_it(&rec);
}

#[tokio::test(start_paused = true)]
async fn auto_push_survives_a_restart() {
    let r = Remote::new();
    let rec = Recorder::new("rec");
    let path = r.base.join("server.db");
    let ts = server(&r, &rec, Some(Store::open(&path).await.unwrap())).await;
    let mut c = ts.client().await.unwrap();
    let sid = new_session(&ts, &mut c, true).await;
    drop(c);
    ts.server.shutdown().await;

    let ts = server(&r, &rec, Some(Store::open(&path).await.unwrap())).await;
    let mut c = ts.client().await.unwrap();
    assert_eq!(config(&mut c, &sid).await["auto_push"], true);
    subscribe(&mut c, &sid, None).await;
    r.repo.write("after.txt", "after\n");
    run_turn(&mut c, &sid, "hello").await;
    let ev = next_push(&mut c).await;
    assert_eq!(ev["automatic"], true);
    assert_eq!(ev["pushed"], true);
    // The driver was opened again, and still never got it.
    assert_eq!(config(&mut c, &sid).await["auto_push"], true);
    no_driver_saw_it(&rec);
}

#[tokio::test(start_paused = true)]
async fn archiving_an_automatic_push_is_opt_in() {
    let r = Remote::new();
    let mut config = ac_server::ServerConfig::default();
    config.workflows.archive_after_push = ac_server::config::ArchiveAfterPush::All;
    let ts = r
        .server(r.limits(None))
        .server_config(config)
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    c.request(
        "session/set_config",
        json!({"session_id": s.id, "key": "auto_push", "value": true}),
    )
    .await
    .unwrap();
    r.repo.write("auto.txt", "one");
    run_turn(&mut c, &s.id, "hello").await;
    assert_eq!(next_push(&mut c).await["pushed"], true);
    assert!(stored(&ts, &s.id).await.archived);
}
