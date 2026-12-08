//! A relayed session's events: order, several receivers, loss and recovery.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod relay_support;

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::model::{ItemBody, MachineStatus};
use ac_protocol::{ItemId, SessionId};
use ac_server::testing::TestClient;
use relay_support::*;
use serde_json::{Value, json};

fn text_of_body(b: &ItemBody) -> Option<String> {
    match b {
        ItemBody::AgentMessage(m) => Some(m.text.clone()),
        _ => None,
    }
}

/// What one client saw of a session after subscribing: checks that the
/// durable events follow the answer's `last_seq` with no gap and no repeat,
/// and that the streamed text adds up to each message's final text.
/// Returns the number of messages completed.
fn check(answer: &Value, events: &[&Event]) -> usize {
    let mut seq = answer["last_seq"].as_u64().unwrap();
    let mut text: std::collections::HashMap<ItemId, String> = Default::default();
    for i in answer["in_flight"].as_array().unwrap() {
        if i["kind"] == "agent_message" {
            let id: ItemId = serde_json::from_value(i["id"].clone()).unwrap();
            text.insert(id, i["text"].as_str().unwrap().to_owned());
        }
    }
    let mut completed = 0;
    for e in events {
        if let Some(s) = e.seq {
            assert_eq!(
                s,
                seq + 1,
                "durable events in order, once each: {:?} {:?}",
                answer["last_seq"],
                events
                    .iter()
                    .map(|e| (e.seq, e.event_type()))
                    .collect::<Vec<_>>()
            );
            seq = s;
        }
        match &e.payload {
            EventPayload::ItemStarted(d) => {
                if let Some(t) = text_of_body(&d.item.body) {
                    text.insert(d.item.id.clone(), t);
                }
            }
            EventPayload::ItemDelta(d) => {
                text.entry(d.item_id.clone()).or_default().push_str(&d.text);
            }
            EventPayload::ItemUpdated(d) => {
                if let Some(t) = d.patch.body.as_ref().and_then(text_of_body) {
                    text.insert(d.item_id.clone(), t);
                }
            }
            EventPayload::ItemCompleted(d) => {
                if let Some(t) = text_of_body(&d.item.body) {
                    assert_eq!(text.get(&d.item.id), Some(&t), "streamed text adds up");
                    completed += 1;
                }
            }
            EventPayload::SyncLost(_) => panic!("unexpected sync.lost"),
            _ => {}
        }
    }
    completed
}

async fn subscribe(c: &mut TestClient, sid: &SessionId, after: Option<u64>) -> Value {
    let mut p = json!({"session_id": sid});
    if let Some(a) = after {
        p["after_seq"] = json!(a);
    }
    c.request("session/subscribe", p).await.unwrap()
}

async fn start(c: &mut TestClient, sid: &SessionId, prompt: &str) {
    c.request(
        "turn/start",
        json!({"session_id": sid, "input": [{"type": "text", "text": prompt}]}),
    )
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn two_receivers_each_get_their_snapshot_then_every_event_once_in_order() {
    let t = two().await;
    let mut a = t.near.client().await.unwrap();
    let mut b = t.near.client().await.unwrap();
    let s = create_in(&mut a, &far_project(&t)).await;
    start(&mut a, &s.id, "script: slow").await;
    let answer_a = subscribe(&mut a, &s.id, None).await;
    assert_eq!(answer_a["mode"], "snapshot");
    // Let some of the reply stream to the first receiver.
    let mut seen_a = Vec::new();
    for _ in 0..5 {
        seen_a.extend(a.until("item.delta").await.unwrap());
    }
    let answer_b = subscribe(&mut b, &s.id, None).await;
    seen_a.extend(a.until("turn.completed").await.unwrap());
    let seen_b = b.until("turn.completed").await.unwrap();
    assert_eq!(check(&answer_a, &seen_a.iter().collect::<Vec<_>>()), 1);
    let done_b = check(&answer_b, &seen_b.iter().collect::<Vec<_>>());
    assert_eq!(done_b, 1);
    // The second receiver joined mid-stream.
    assert!(!answer_b["in_flight"].as_array().unwrap().is_empty());

    // A second turn: both get every event, once.
    let last_a = seen_a.iter().filter_map(|e| e.seq).max().unwrap();
    let last_b = seen_b.iter().filter_map(|e| e.seq).max().unwrap();
    assert_eq!(last_a, last_b);
    start(&mut b, &s.id, "again").await;
    let more_a = a.until("turn.completed").await.unwrap();
    let more_b = b.until("turn.completed").await.unwrap();
    let seqs = |v: &[Event]| v.iter().filter_map(|e| e.seq).collect::<Vec<_>>();
    assert_eq!(seqs(&more_a), seqs(&more_b));
    assert_eq!(seqs(&more_a)[0], last_a + 1);
    let answer = json!({"last_seq": last_a, "in_flight": []});
    assert_eq!(check(&answer, &more_a.iter().collect::<Vec<_>>()), 1);

    // One leaves; the other still gets the next turn.
    a.request("session/unsubscribe", json!({"session_id": s.id}))
        .await
        .unwrap();
    // What arrived before the answer was sent before it.
    a.take_events();
    start(&mut b, &s.id, "third").await;
    b.until("turn.completed").await.unwrap();
    a.poll().unwrap();
    assert!(session_events(&a.take_events(), &s.id).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_lost_link_loses_sync_then_calls_are_unavailable_until_it_is_back() {
    let t = two().await;
    let mut a = t.near.client().await.unwrap();
    a.request("server/subscribe", json!({})).await.unwrap();
    let s = create_in(&mut a, &far_project(&t)).await;
    let answer = subscribe(&mut a, &s.id, None).await;
    start(&mut a, &s.id, "script: slow").await;
    a.until("item.delta").await.unwrap();

    t.net.set_down(HOST, true);
    t.net.cut(HOST);
    let lost = a
        .events_until(|e| e.session_id.as_ref() == Some(&s.id) && e.event_type() == "sync.lost")
        .await
        .unwrap();
    let last = lost
        .iter()
        .filter_map(|e| e.seq)
        .max()
        .unwrap_or(answer["last_seq"].as_u64().unwrap());
    let m = wait_status(&mut a, &t.mid, MachineStatus::Disconnected).await;
    assert!(m.detail.unwrap().contains("Connection refused"));

    for (method, params) in [
        (
            "turn/start",
            json!({"session_id": s.id, "input": [{"type": "text", "text": "x"}]}),
        ),
        ("session/subscribe", json!({"session_id": s.id})),
        ("agent/list", json!({"machine_id": t.mid})),
    ] {
        let e = a.request(method, params).await.unwrap_err();
        assert_eq!(code(&e), -32008, "{method}");
    }

    t.net.set_down(HOST, false);
    a.request("machine/connect", json!({"machine_id": t.mid}))
        .await
        .unwrap();
    wait_status(&mut a, &t.mid, MachineStatus::Connected).await;
    // Resubscribing with the last seq replays what was missed.
    let again = subscribe(&mut a, &s.id, Some(last)).await;
    assert_eq!(again["mode"], "replay");
    let events: Vec<Event> = serde_json::from_value(again["events"].clone()).unwrap();
    let rest = if events.iter().any(|e| e.event_type() == "turn.completed") {
        Vec::new()
    } else {
        a.until("turn.completed").await.unwrap()
    };
    let all: Vec<&Event> = events.iter().chain(rest.iter()).collect();
    let seqs: Vec<u64> = all.iter().filter_map(|e| e.seq).collect();
    let want: Vec<u64> = (last + 1..=last + seqs.len() as u64).collect();
    assert_eq!(seqs, want);
    assert!(all.iter().any(|e| e.event_type() == "turn.completed"));
}

#[tokio::test(start_paused = true)]
async fn the_bridge_losing_its_server_is_a_loss_and_its_return_a_reconnect() {
    let t = two().await;
    let mut a = t.near.client().await.unwrap();
    a.request("server/subscribe", json!({})).await.unwrap();
    let s = create_in(&mut a, &far_project(&t)).await;
    subscribe(&mut a, &s.id, None).await;
    let attempts = t.net.attempts(HOST);

    t.net.bridge_blip(HOST);
    a.events_until(|e| e.session_id.as_ref() == Some(&s.id) && e.event_type() == "sync.lost")
        .await
        .unwrap();
    let m = wait_status(&mut a, &t.mid, MachineStatus::Connecting).await;
    assert!(m.detail.is_some());
    wait_status(&mut a, &t.mid, MachineStatus::Connected).await;
    // The same connection: no new attempt was needed.
    assert_eq!(t.net.attempts(HOST), attempts);

    let answer = subscribe(&mut a, &s.id, None).await;
    start(&mut a, &s.id, "after the blip").await;
    let seen = a.until("turn.completed").await.unwrap();
    assert_eq!(check(&answer, &session_events(&seen, &s.id)), 1);
}

async fn wait_receivers(t: &Two, sid: &SessionId, n: usize) {
    for _ in 0..200 {
        if t.near.server.relayed_receivers(sid) == n {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!(
        "{} receivers, expected {n}",
        t.near.server.relayed_receivers(sid)
    );
}

#[tokio::test(start_paused = true)]
async fn a_closed_connection_stops_receiving_without_waiting_for_an_event() {
    let t = two().await;
    let mut a = t.near.client().await.unwrap();
    let s = create_in(&mut a, &far_project(&t)).await;
    subscribe(&mut a, &s.id, None).await;
    let mut b = t.near.client().await.unwrap();
    let answer = subscribe(&mut b, &s.id, None).await;
    assert_eq!(t.near.server.relayed_receivers(&s.id), 2);

    drop(a);
    wait_receivers(&t, &s.id, 1).await;
    // The receiver that stays is not disturbed.
    start(&mut b, &s.id, "still here").await;
    let seen = b.until("turn.completed").await.unwrap();
    assert_eq!(check(&answer, &session_events(&seen, &s.id)), 1);

    drop(b);
    wait_receivers(&t, &s.id, 0).await;
}

#[tokio::test(start_paused = true)]
async fn the_far_feed_is_republished_stamped() {
    let t = two().await;
    let mut a = t.near.client().await.unwrap();
    a.request("server/subscribe", json!({})).await.unwrap();
    let mut f = t.far.client().await.unwrap();
    let s = create_in(&mut f, &t.far.project).await;
    a.events_until(
        |e| matches!(&e.payload, EventPayload::SessionCreated(d) if d.session.id == s.id),
    )
    .await
    .unwrap();
    f.request(
        "project/update",
        json!({"project_id": t.far.project.id, "archived": true}),
    )
    .await
    .unwrap();
    let got = a
        .events_until(|e| matches!(&e.payload, EventPayload::ProjectChanged(d) if d.project.id == t.far.project.id))
        .await
        .unwrap();
    let EventPayload::ProjectChanged(d) = &got.last().unwrap().payload else {
        unreachable!()
    };
    assert_eq!(d.project.machine_id.as_ref(), Some(&t.mid));
    assert!(d.project.position.is_some());
    assert!(d.project.archived);
    // An answer that carries a project is stamped too.
    let r = a
        .request(
            "project/update",
            json!({"project_id": t.far.project.id, "archived": false}),
        )
        .await
        .unwrap();
    assert_eq!(r["project"]["machine_id"], json!(t.mid));
    assert!(r["project"]["position"].is_u64());
}
