//! A failed interrupt (not a crash) closes the driver session, but what the
//! driver had already sent is applied first.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common::wrap::Wrap;
use crate::common::*;
use ac_driver_api::protocol::DriverError;
use ac_protocol::events::EventPayload;
use ac_protocol::model::{StopReason, TokenUsage, TurnStatus, Usage};
use ac_server::config::AgentDefinition;
use ac_server::testing::TestServer;
use serde_json::json;

#[tokio::test(start_paused = true)]
async fn a_failed_interrupt_keeps_the_completion_the_driver_already_sent() {
    let wrap = Wrap::new("wrap");
    let ts = TestServer::builder()
        .driver("wrap", wrap.clone())
        .agent(AgentDefinition::new("w", "wrap", "W"))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "w").await;
    subscribe(&mut c, &s.id, None).await;
    start(&mut c, &s.id, "script: interrupt").await;
    c.events_until(|e| matches!(&e.payload, EventPayload::ItemDelta(_)))
        .await
        .unwrap();
    let usage = Usage {
        tokens: Some(TokenUsage {
            input: Some(42),
            output: Some(7),
            ..TokenUsage::default()
        }),
        ..Usage::default()
    };
    *wrap.hooks.complete_before_failing.lock().unwrap() = Some(usage);
    *wrap.hooks.interrupt_error.lock().unwrap() = Some(DriverError::InvalidState {
        message: "the harness is wedged".into(),
    });
    let r = c
        .request("turn/interrupt", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert!(r["turn_id"].is_string());
    let events = c.until("turn.completed").await.unwrap();
    let turn = turn_completed(&events);
    // The driver's own completion, not an interrupted turn without usage.
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.stop_reason, Some(StopReason::EndTurn));
    let tokens = turn.usage.tokens.unwrap();
    assert_eq!((tokens.input, tokens.output), (Some(42), Some(7)));
    let rows = ts
        .server
        .store()
        .usage_turns(ac_protocol::methods::UsageTurnsParams::default())
        .await
        .unwrap();
    assert_eq!(rows.items.len(), 1);
    // Exactly one completion.
    c.poll().unwrap();
    assert!(
        !types(&c.take_events()).contains(&"turn.completed"),
        "a second turn.completed"
    );
}
