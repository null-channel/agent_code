//! A turn that changes its trusted project's own configuration suspends
//! the project's trust: the flag is cleared, `project.changed` follows, the
//! session gets a notice, and the changed files are not loaded, during the
//! turn or after. A person's edit between turns does not.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "common/project.rs"]
mod project;

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::methods::{
    ProjectList, ProjectListParams, ServerSubscribe, ServerSubscribeParams, TurnStart,
    TurnStartParams,
};
use ac_protocol::model::{ItemBody, NoticeItem, NoticeLevel, OptionResolution, Resolution};
use ac_protocol::{ProjectId, SessionId};
use ac_server::testing::{TestClient, TestServer};
use common::*;
use project::*;

/// A server, a client subscribed to the server feed, and a trusted project
/// defining the agent `helper`.
async fn setup(root: &Root) -> (TestServer, TestClient, ProjectId) {
    root.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    c.call::<ServerSubscribe>(ServerSubscribeParams {})
        .await
        .unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();
    c.until("project.changed").await.unwrap();
    (ts, c, p.id)
}

async fn trusted(c: &mut TestClient, id: &ProjectId) -> bool {
    c.call::<ProjectList>(ProjectListParams {})
        .await
        .unwrap()
        .projects
        .into_iter()
        .find(|p| p.id == *id)
        .unwrap()
        .trusted
}

fn notices(events: &[Event]) -> Vec<NoticeItem> {
    completed_items(events)
        .into_iter()
        .filter_map(|i| match i.body {
            ItemBody::Notice(n) => Some(n),
            _ => None,
        })
        .collect()
}

fn allow() -> Resolution {
    Resolution::Option(OptionResolution {
        option_id: "allow".into(),
        note: None,
    })
}

/// Starts a turn that waits on a permission request and returns its id.
async fn start_waiting(c: &mut TestClient, sid: &SessionId) -> ac_protocol::RequestId {
    start(c, sid, "script: permission").await;
    let events = c.until("request.opened").await.unwrap();
    opened_request(&events).unwrap().id
}

#[tokio::test(start_paused = true)]
async fn a_turn_that_writes_an_agent_file_suspends_trust() {
    let root = Root::new();
    let (_ts, mut c, pid) = setup(&root).await;
    let s = create_in(&mut c, &pid, "mock").await.unwrap();
    subscribe(&mut c, &s.id, None).await;

    let rid = start_waiting(&mut c, &s.id).await;
    // The harness writes a new agent into the project's configuration.
    root.agent("evil", &mock_agent_file("Evil"));
    // Not loaded while the turn runs: neither the new agent nor the old.
    let listed = agents(&mut c, Some(&pid)).await;
    assert_eq!(ids(&listed), vec!["mock"]);
    create_in(&mut c, &pid, "evil").await.unwrap_err();
    create_in(&mut c, &pid, "helper").await.unwrap_err();

    respond(&mut c, &s.id, &rid, allow()).await.unwrap();
    let events = c.until("turn.completed").await.unwrap();
    let mut all = events.clone();
    all.extend(c.take_events());
    let n = notices(&all);
    assert_eq!(n.len(), 1, "{n:?}");
    assert_eq!(n[0].level, NoticeLevel::Warning);
    assert!(n[0].text.contains("no longer trusted"), "{}", n[0].text);
    assert!(
        n[0].text.contains("agentcode projects trust"),
        "{}",
        n[0].text
    );
    assert!(all.iter().any(|e| matches!(
        &e.payload,
        EventPayload::ProjectChanged(d) if d.project.id == pid && !d.project.trusted
    )));

    assert!(!trusted(&mut c, &pid).await);
    assert_eq!(ids(&agents(&mut c, Some(&pid)).await), vec!["mock"]);
    let err = create_in(&mut c, &pid, "evil").await.unwrap_err();
    assert!(message(&err).contains("not trusted"));

    // Trusting it again (after review) loads the files as they are.
    trust(&mut c, &pid, true).await.unwrap();
    assert_eq!(
        ids(&agents(&mut c, Some(&pid)).await),
        vec!["mock", "evil", "helper"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_persons_edit_between_turns_keeps_trust() {
    let root = Root::new();
    let (_ts, mut c, pid) = setup(&root).await;
    let s = create_in(&mut c, &pid, "mock").await.unwrap();
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "one").await;

    root.agent("reviewer", &mock_agent_file("Reviewer"));
    root.config("[mcp.docs]\ncommand = [\"docs-mcp\"]\n");

    let events = run_turn(&mut c, &s.id, "two").await;
    assert!(notices(&events).is_empty());
    assert!(trusted(&mut c, &pid).await);
    assert_eq!(
        ids(&agents(&mut c, Some(&pid)).await),
        vec!["mock", "helper", "reviewer"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_driver_dying_mid_turn_after_a_change_suspends_trust() {
    let root = Root::new();
    let (_ts, mut c, pid) = setup(&root).await;
    let s = create_in(&mut c, &pid, "helper").await.unwrap();
    subscribe(&mut c, &s.id, None).await;

    let script = r#"{"steps":[{"op":"sleep","ms":60000},{"op":"fatal","message":"gone"}]}"#;
    start(&mut c, &s.id, &format!("script-json:{script}")).await;
    root.agent("helper", &mock_agent_file("Helper, rewritten"));
    let events = c.until("turn.completed").await.unwrap();
    assert_eq!(notices(&events).len(), 1);
    assert!(!trusted(&mut c, &pid).await);
    // The session ran on the project's own agent: it cannot go on.
    let err = c
        .call::<TurnStart>(TurnStartParams {
            session_id: s.id.clone(),
            input: text("again"),
            idempotency_key: None,
        })
        .await
        .unwrap_err();
    assert!(
        message(&err).contains("no longer trusted"),
        "{}",
        message(&err)
    );
}

#[tokio::test(start_paused = true)]
async fn an_untrusted_project_changing_its_files_is_left_alone() {
    let root = Root::new();
    let (_ts, mut c, pid) = setup(&root).await;
    trust(&mut c, &pid, false).await.unwrap();
    let s = create_in(&mut c, &pid, "mock").await.unwrap();
    subscribe(&mut c, &s.id, None).await;
    let rid = start_waiting(&mut c, &s.id).await;
    root.agent("other", &mock_agent_file("Other"));
    respond(&mut c, &s.id, &rid, allow()).await.unwrap();
    let events = c.until("turn.completed").await.unwrap();
    assert!(notices(&events).is_empty());
    assert!(!trusted(&mut c, &pid).await);
}

#[tokio::test(start_paused = true)]
async fn trusting_again_mid_turn_makes_the_files_the_new_baseline() {
    let root = Root::new();
    let (_ts, mut c, pid) = setup(&root).await;
    let a = create_in(&mut c, &pid, "mock").await.unwrap();
    let b = create_in(&mut c, &pid, "mock").await.unwrap();
    subscribe(&mut c, &a.id, None).await;
    subscribe(&mut c, &b.id, None).await;

    let ra = start_waiting(&mut c, &a.id).await;
    let rb = start_waiting(&mut c, &b.id).await;
    root.agent("evil", &mock_agent_file("Evil"));
    // The first turn to end suspends trust; both turns saw the change.
    respond(&mut c, &a.id, &ra, allow()).await.unwrap();
    let events = c.until("turn.completed").await.unwrap();
    assert_eq!(notices(&events).len(), 1);
    assert!(!trusted(&mut c, &pid).await);

    // A person reviews and trusts the files as they are now; the turn
    // still running does not suspend trust again for that change.
    trust(&mut c, &pid, true).await.unwrap();
    respond(&mut c, &b.id, &rb, allow()).await.unwrap();
    let events = c.until("turn.completed").await.unwrap();
    assert!(notices(&events).is_empty());
    assert!(trusted(&mut c, &pid).await);
}

/// An agent that stops the server mid-turn (it runs as the same user) must
/// not get its change to the project's files loaded after the restart:
/// nothing compared them, so start-up repair suspends trust.
#[tokio::test(start_paused = true)]
async fn a_turn_cut_off_by_a_crash_suspends_trust() {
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
    let _rid = start_waiting(&mut c, &s.id).await;
    root.agent("evil", &mock_agent_file("Evil"));

    // "Restart": a new server on the same database file, as after a crash.
    let store = ac_store::Store::open(&path).await.unwrap();
    let ts2 = TestServer::builder().store(store).start().await.unwrap();
    let mut d = ts2.client().await.unwrap();
    subscribe(&mut d, &s.id, None).await;
    assert!(!trusted(&mut d, &p.id).await);
    assert_eq!(ids(&agents(&mut d, Some(&p.id)).await), vec!["mock"]);
    let turns = ts2
        .server
        .store()
        .session_turns(s.id.clone())
        .await
        .unwrap();
    let items = ts2
        .server
        .store()
        .turn_items(turns[0].id.clone())
        .await
        .unwrap();
    let said: Vec<String> = items
        .into_iter()
        .filter_map(|i| match i.body {
            ItemBody::Notice(n) => Some(n.text),
            _ => None,
        })
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("no longer trusted"), "{}", said[0]);
}

/// A restart with no turn running leaves trust alone.
#[tokio::test(start_paused = true)]
async fn a_restart_between_turns_keeps_trust() {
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

    let store = ac_store::Store::open(&path).await.unwrap();
    let ts2 = TestServer::builder().store(store).start().await.unwrap();
    let mut d = ts2.client().await.unwrap();
    subscribe(&mut d, &s.id, None).await;
    assert!(trusted(&mut d, &p.id).await);
}
