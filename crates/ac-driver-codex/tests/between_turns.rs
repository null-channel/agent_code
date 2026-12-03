//! Server requests Codex sends outside a turn (an MCP elicitation it could
//! not tie to one) on the fake app-server.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_protocol::driver::DriverEvent;
use ac_protocol::model::{OptionResolution, RequestBody, Resolution};
use common::{driver, open_params, open_with, text};
use serde_json::{Value, json};

async fn wait_for_reply(world: &common::World, id: u64) -> Value {
    for _ in 0..200 {
        let found = world
            .replies
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.get("id") == Some(&json!(id)))
            .cloned();
        if let Some(r) = found {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the driver never answered server request {id}");
}

#[tokio::test]
async fn a_request_opened_between_turns_survives_the_next_turn() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let thread = world
        .threads
        .lock()
        .unwrap()
        .keys()
        .next()
        .cloned()
        .unwrap();

    world.inject(json!({
        "id": 9001,
        "method": "mcpServer/elicitation/request",
        "params": {"threadId": thread, "turnId": null, "serverName": "docs",
                   "mode": "url", "message": "Sign in to docs", "url": "https://example.invalid/",
                   "elicitationId": "el-1"}
    }));
    let opened = s.next().await;
    let DriverEvent::RequestOpened(req) = opened else {
        panic!("expected request_opened, got {opened:?}")
    };
    assert!(matches!(req.request.body, RequestBody::Permission(_)));
    let id = req.request.id.clone();

    // A whole turn runs and ends while the request stays open.
    let events = s.turn(text("transcript: plain")).await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, DriverEvent::RequestWithdrawn(w) if w.request_id == id)),
        "a request from outside the turn was withdrawn with it"
    );

    // It is still answerable, and the answer reaches Codex.
    s.resolve(
        &id,
        Resolution::Option(OptionResolution {
            option_id: "accept".into(),
            note: None,
        }),
    )
    .await;
    let reply = wait_for_reply(&world, 9001).await;
    assert_eq!(reply["result"]["action"], json!("accept"));

    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:?}");
}
