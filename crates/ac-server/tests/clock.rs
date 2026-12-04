//! Every timestamp the server makes comes from its clock seam, and a test
//! can fix the server's identity: a recorded session is the same on every
//! run.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_protocol::events::EventPayload;
use ac_protocol::methods::ServerIdentity;
use ac_protocol::{ServerId, Timestamp};
use ac_server::Clock;
use ac_server::testing::{FakeWorkspace, TestServer};
use common::*;
use serde_json::json;

struct Fixed(Timestamp);

impl Clock for Fixed {
    fn now(&self) -> Timestamp {
        self.0
    }
}

fn at() -> Timestamp {
    Timestamp::from_unix_millis(1_700_000_000_000).unwrap()
}

fn identity() -> ServerIdentity {
    ServerIdentity {
        id: ServerId::parse("srv_fixed").unwrap_or_else(|_| ServerId::generate()),
        name: "fixed".into(),
        version: "0.0.0".into(),
        built_at: None,
    }
}

#[tokio::test(start_paused = true)]
async fn timestamps_come_from_the_clock_and_the_identity_can_be_fixed() {
    let ws = FakeWorkspace::new();
    ws.write("a.txt", "one\n");
    let ts = TestServer::builder()
        .clock(Arc::new(Fixed(at())))
        .identity(identity())
        .workspace(ws.clone())
        .start()
        .await
        .unwrap();
    assert_eq!(ts.project.created_at, at());
    let mut c = ts.raw_client(ac_server::PeerInfo::trusted_local());
    let init = c.initialize(None).await.unwrap();
    assert_eq!(init.server, identity());
    let info = c.request("server/info", json!({})).await.unwrap();
    assert_eq!(info["started_at"], serde_json::to_value(at()).unwrap());

    c.request("server/subscribe", json!({})).await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    assert_eq!((s.created_at, s.updated_at), (at(), at()));
    subscribe(&mut c, &s.id, None).await;
    start(&mut c, &s.id, "script: permission").await;
    let mut events = c.until("request.opened").await.unwrap();
    let req = opened_request(&events).unwrap();
    respond(
        &mut c,
        &s.id,
        &req.id,
        ac_protocol::model::Resolution::Option(ac_protocol::model::OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap();
    events.extend(c.until("turn.completed").await.unwrap());
    c.request("session/update", json!({"session_id": s.id, "title": "x"}))
        .await
        .unwrap();
    events.extend(c.until("session.updated").await.unwrap());
    c.poll().unwrap();
    events.extend(c.take_events());
    assert!(events.len() > 5, "{:?}", types(&events));
    for e in &events {
        assert_eq!(e.ts, at(), "{}", e.event_type());
        match &e.payload {
            EventPayload::TurnStarted(t) => assert_eq!(t.turn.started_at, at()),
            EventPayload::TurnCompleted(t) => {
                assert_eq!(t.turn.started_at, at());
                assert_eq!(t.turn.completed_at, Some(at()));
            }
            EventPayload::ItemStarted(i) => assert_eq!(i.item.created_at, at()),
            EventPayload::ItemCompleted(i) => {
                assert_eq!(i.item.created_at, at());
                assert_eq!(i.item.completed_at, Some(at()));
            }
            EventPayload::RequestOpened(r) => assert_eq!(r.request.created_at, at()),
            EventPayload::RequestResolved(r) => {
                assert_eq!(r.request.created_at, at());
                assert_eq!(r.request.resolved_at, Some(at()));
            }
            EventPayload::SessionUpdated(p) => {
                assert!(p.updated_at.is_none_or(|u| u == at()));
            }
            _ => {}
        }
    }
}
