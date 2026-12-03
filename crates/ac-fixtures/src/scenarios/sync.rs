//! Scenarios about sync: reconnects with replay and snapshot, a slow
//! consumer, paging back through a long session, and elided image data.

use std::time::Duration;

use ac_protocol::Timestamp;
use ac_protocol::events::EventPayload;
use ac_protocol::model::ItemBody;
use ac_server::Limits;
use ac_store::EventRetention;
use serde_json::{Value, json};

use super::{
    Scenario, create, default_setup, editor, option, prompt_for, respond, run_turn, start, web,
};
use crate::recorder::{FixtureError, Recorder, ServerSetup};

/// A one-pixel PNG.
pub(crate) const PIXEL_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

fn small_queue() -> ServerSetup {
    ServerSetup {
        limits: Some(Limits {
            outbound_queue: 6,
            ..Limits::default()
        }),
        workspace: false,
    }
}

pub(super) fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "reconnect_replay",
            description: "The client drops mid-stream and reconnects with its last seq: a replay whose in_flight holds the partial message, then live deltas.",
            script: "slow",
            scripts: &["slow"],
            setup: default_setup,
            runner: custom!(reconnect_replay),
        },
        Scenario {
            name: "reconnect_snapshot",
            description: "The client drops; its cursor is pruned meanwhile, so the resubscribe gets a snapshot with the in-progress tool call and the open request.",
            script: "permission",
            scripts: &["plain", "permission"],
            setup: default_setup,
            runner: custom!(reconnect_snapshot),
        },
        Scenario {
            name: "slow_consumer",
            description: "A client that stops reading fills its queue: sync.lost, then it resubscribes with its last seq and is live again.",
            script: "long",
            scripts: &["long", "plain"],
            setup: small_queue,
            runner: custom!(slow_consumer),
        },
        Scenario {
            name: "paging",
            description: "A second client joins a five-turn session with a small max_bytes window, so the snapshot's oldest turn is partial; it pages back two turns at a time.",
            script: "plain",
            scripts: &["plain"],
            setup: default_setup,
            runner: custom!(paging),
        },
        Scenario {
            name: "image",
            description: "A prompt with an image: events and snapshots leave its data out; session/item returns it in full.",
            script: "plain",
            scripts: &["plain"],
            setup: default_setup,
            runner: custom!(image),
        },
    ]
}

async fn reconnect_replay(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Reconnect").await?;
    a.subscribe(&sid, None, None).await?;
    start(&mut a, &sid, &prompt_for("slow", "Stream slowly")).await?;
    a.until_event(|e| matches!(e.payload, EventPayload::ItemDelta(_)))
        .await?;
    a.checkpoint("before_disconnect");
    a.disconnect("disconnect");
    // The stream goes on while nobody listens.
    tokio::time::sleep(Duration::from_secs(3)).await;
    a.reconnect().await?;
    let last = a.last_seq(&sid);
    let r = a.subscribe(&sid, last, None).await?;
    if r.get("mode").and_then(Value::as_str) != Some("replay") {
        return Err(FixtureError::Unexpected(format!(
            "expected a replay, got {r}"
        )));
    }
    a.checkpoint("after_replay");
    a.until("turn.completed").await?;
    a.settle().await
}

async fn reconnect_snapshot(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Snapshot").await?;
    a.subscribe(&sid, None, None).await?;
    run_turn(&mut a, &sid, &prompt_for("plain", "first")).await?;
    start(
        &mut a,
        &sid,
        &prompt_for("permission", "Clean the build directory"),
    )
    .await?;
    a.disconnect("disconnect");
    // The turn reaches its permission request; then old events are pruned.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 86_400_000)
        .ok_or_else(|| FixtureError::Unexpected("time out of range".into()))?;
    rec.store(move |s| async move {
        s.prune_events(EventRetention {
            before,
            keep_latest: 2,
        })
        .await
    })
    .await?;
    a.reconnect().await?;
    let last = a.last_seq(&sid);
    let r = a.subscribe(&sid, last, None).await?;
    if r.get("mode").and_then(Value::as_str) != Some("snapshot") {
        return Err(FixtureError::Unexpected(format!(
            "expected a snapshot, got {r}"
        )));
    }
    a.checkpoint("after_snapshot");
    let rid = r
        .get("requests")
        .and_then(Value::as_array)
        .and_then(|rs| rs.iter().find(|q| q.get("status") == Some(&json!("open"))))
        .and_then(|q| q.get("id"))
        .and_then(Value::as_str)
        .ok_or_else(|| FixtureError::Unexpected("no open request in the snapshot".into()))?
        .to_owned();
    respond(&mut a, &sid, &rid, option("allow")).await?;
    a.until("turn.completed").await?;
    a.settle().await
}

async fn slow_consumer(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Slow consumer").await?;
    a.subscribe(&sid, None, None).await?;
    let input = super::text_input(&prompt_for("long", "Tell me a story"));
    let id = a
        .send("turn/start", json!({"session_id": sid, "input": input}))
        .await?;
    // Do not read while the turn runs.
    tokio::time::sleep(Duration::from_secs(30)).await;
    a.response(&id).await?.map_err(|error| FixtureError::Rpc {
        method: "turn/start".into(),
        error,
    })?;
    a.until("sync.lost").await?;
    a.settle().await?;
    a.checkpoint("sync_lost");
    let last = a.last_seq(&sid);
    a.subscribe(&sid, last, None).await?;
    a.checkpoint("after_resubscribe");
    run_turn(&mut a, &sid, &prompt_for("plain", "again")).await?;
    Ok(())
}

fn ids(items: &Value) -> Vec<String> {
    items
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|i| i.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// A prompt of about 2 KB, so a few items fill a small `max_bytes`.
fn long_prompt(i: usize) -> String {
    let filler = "The quick brown fox jumps over the lazy dog. ".repeat(44);
    format!("prompt {i}: {filler}")
}

/// The `window.max_bytes` of the paging scenario's snapshot: room for the
/// newest turn and only the reply of the turn before it (found by trying;
/// the scenario fails if the oldest turn stops being partial).
const PAGING_MAX_BYTES: u64 = 26_000;

async fn paging(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Long session").await?;
    a.subscribe(&sid, None, None).await?;
    for i in 1..=5 {
        run_turn(&mut a, &sid, &prompt_for("plain", &long_prompt(i))).await?;
    }
    let mut b = web(rec).await?;
    let window = json!({"turns": 3, "max_bytes": PAGING_MAX_BYTES});
    let snap = b.subscribe(&sid, None, Some(window)).await?;
    b.checkpoint("snapshot");
    let turns = snap
        .get("turns")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let items = snap
        .get("items")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if items % 2 == 0 || turns * 2 <= items {
        return Err(FixtureError::Unexpected(format!(
            "the snapshot's oldest turn is not partial ({turns} turns, {items} items); adjust PAGING_MAX_BYTES"
        )));
    }
    let mut held = ids(snap.get("items").unwrap_or(&Value::Null));
    let mut has_older = snap.get("has_older") == Some(&json!(true));
    let mut page = 0;
    while has_older {
        page += 1;
        let oldest = held
            .first()
            .cloned()
            .ok_or_else(|| FixtureError::Unexpected("no item to page from".into()))?;
        let r = b
            .call(
                "session/items",
                json!({"session_id": sid, "before_item": oldest, "limit": 2}),
            )
            .await?;
        let mut older = ids(r.get("items").unwrap_or(&Value::Null));
        if older.is_empty() {
            return Err(FixtureError::Unexpected("an empty page".into()));
        }
        older.extend(held);
        held = older;
        has_older = r.get("has_older") == Some(&json!(true));
        b.checkpoint(&format!("page_{page}"));
    }
    a.settle().await?;
    b.settle().await
}

async fn image(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Image").await?;
    a.subscribe(&sid, None, None).await?;
    let input = json!([
        {"type": "text", "text": prompt_for("plain", "What is in this picture?")},
        {"type": "image", "media_type": "image/png", "data": PIXEL_PNG}
    ]);
    a.call("turn/start", json!({"session_id": sid, "input": input}))
        .await?;
    let events = a.until("turn.completed").await?;
    a.settle().await?;
    let item_id = events
        .iter()
        .find_map(|e| match &e.payload {
            EventPayload::ItemCompleted(d) if matches!(d.item.body, ItemBody::UserMessage(_)) => {
                Some(d.item.id.to_string())
            }
            _ => None,
        })
        .ok_or_else(|| FixtureError::Unexpected("no user message".into()))?;
    a.checkpoint("image_elided");
    a.call(
        "session/item",
        json!({"session_id": sid, "item_id": item_id}),
    )
    .await?;
    let mut b = web(rec).await?;
    b.subscribe(&sid, None, None).await?;
    b.settle().await?;
    a.settle().await
}
