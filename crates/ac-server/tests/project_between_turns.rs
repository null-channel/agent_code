//! A change to a trusted project's own configuration made between two
//! turns of a session is loaded, but never silently, even when the server
//! was stopped while it was made.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "common/project.rs"]
mod project;

use ac_protocol::events::Event;
use ac_protocol::model::{ItemBody, NoticeItem};
use ac_server::testing::TestServer;
use common::*;
use project::*;

fn notices(events: &[Event]) -> Vec<NoticeItem> {
    completed_items(events)
        .into_iter()
        .filter_map(|i| match i.body {
            ItemBody::Notice(n) => Some(n),
            _ => None,
        })
        .collect()
}

/// The digest a session's last turn ended with is stored: a change made
/// while the server was stopped gets the notice on the next turn after a
/// restart, and a restart with no change says nothing.
#[tokio::test(start_paused = true)]
async fn a_change_made_while_the_server_was_stopped_is_said() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let store = ac_store::Store::open(&path).await.unwrap();
    let ts = TestServer::builder().store(store).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();
    let s = create_in(&mut c, &p.id, "mock").await.unwrap();
    let quiet = create_in(&mut c, &p.id, "mock").await.unwrap();
    subscribe(&mut c, &s.id, None).await;
    subscribe(&mut c, &quiet.id, None).await;
    run_turn(&mut c, &s.id, "one").await;
    run_turn(&mut c, &quiet.id, "one").await;
    drop(c);
    drop(ts);

    // A restart with nothing changed: no notice.
    let store = ac_store::Store::open(&path).await.unwrap();
    let ts = TestServer::builder().store(store).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    subscribe(&mut c, &quiet.id, None).await;
    let events = run_turn(&mut c, &quiet.id, "two").await;
    assert!(notices(&events).is_empty(), "{:?}", notices(&events));
    drop(c);
    drop(ts);

    // Changed while stopped.
    root.agent("helper", &mock_agent_file("Helper, changed"));
    let store = ac_store::Store::open(&path).await.unwrap();
    let ts = TestServer::builder().store(store).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    subscribe(&mut c, &s.id, None).await;
    let events = run_turn(&mut c, &s.id, "two").await;
    let n = notices(&events);
    assert_eq!(n.len(), 1, "{n:?}");
    assert!(n[0].text.contains("changed since"), "{}", n[0].text);
    let events = run_turn(&mut c, &s.id, "three").await;
    assert!(notices(&events).is_empty());
}

/// Trusting the project again stores what was trusted as the baseline of
/// every session in it, also those not loaded, so a reviewed change does
/// not get the notice after a restart.
#[tokio::test(start_paused = true)]
async fn trusting_again_is_the_stored_baseline() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let store = ac_store::Store::open(&path).await.unwrap();
    let ts = TestServer::builder().store(store).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();
    let s = create_in(&mut c, &p.id, "mock").await.unwrap();
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "one").await;
    root.agent("helper", &mock_agent_file("Helper, reviewed"));
    trust(&mut c, &p.id, true).await.unwrap();
    drop(c);
    drop(ts);

    let store = ac_store::Store::open(&path).await.unwrap();
    let ts = TestServer::builder().store(store).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    subscribe(&mut c, &s.id, None).await;
    let events = run_turn(&mut c, &s.id, "two").await;
    assert!(notices(&events).is_empty(), "{:?}", notices(&events));
}
