//! Every built-in mock script, end to end through the connection API.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use crate::common::*;
use ac_protocol::events::EventPayload;
use ac_protocol::methods::{SessionGet, SessionGetParams, TurnInterrupt, TurnInterruptParams};
use ac_protocol::model::{
    Answer, AnswersResolution, ItemBody, OptionResolution, Resolution, SessionStatus, StopReason,
    ToolContent, TurnStatus,
};
use ac_server::testing::TestServer;

async fn session() -> (
    TestServer,
    ac_server::testing::TestClient,
    ac_protocol::SessionId,
) {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    (ts, c, s.id)
}

#[tokio::test(start_paused = true)]
async fn joining_and_reconnecting_restore_the_latest_report_per_limit() {
    let (ts, mut c, sid) = session().await;
    let events = run_turn(
        &mut c,
        &sid,
        r#"script-json: {"steps":[
        {"op":"rate_limit","info":{"limit":"5h","status":"allowed","used_fraction":0.2}},
        {"op":"rate_limit","info":{"limit":"1w","status":"allowed","used_fraction":0.4}},
        {"op":"rate_limit","info":{"limit":"5h","status":"warning","used_fraction":0.9}}
    ]}"#,
    )
    .await;
    let reports: Vec<_> = events
        .iter()
        .filter(|e| e.event_type() == "rate_limit.updated")
        .collect();
    assert_eq!(reports.len(), 3);
    let mut other = ts.client().await.unwrap();
    for after in [None, events.last().unwrap().seq] {
        subscribe(&mut other, &sid, after).await;
        for expected in &reports[1..] {
            let received = other.until("rate_limit.updated").await.unwrap();
            assert_eq!(received.last(), Some(*expected));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn plain_records_user_message_and_reply() {
    let (_ts, mut c, sid) = session().await;
    let events = run_turn(&mut c, &sid, "hello").await;
    assert_gapless(&events);
    let t = types(&events);
    assert_eq!(
        &t[..4],
        [
            "turn.started",
            "item.started",
            "item.completed",
            "session.updated"
        ]
    );
    let items = completed_items(&events);
    assert!(matches!(&items[0].body, ItemBody::UserMessage(_)));
    assert_eq!(agent_texts(&events), vec!["You said: hello"]);
    let turn = turn_completed(&events);
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.stop_reason, Some(StopReason::EndTurn));
    let usage = turn.usage;
    assert!(usage.duration_ms.is_some());
    assert_eq!(usage.tool_calls, Some(0));
    assert!(usage.tokens.is_some());
    // The session went back to idle and carries the totals.
    let after = c.until("session.updated").await.unwrap();
    let EventPayload::SessionUpdated(p) = &after.last().unwrap().payload else {
        panic!()
    };
    assert_eq!(p.status, Some(SessionStatus::Idle));
    let s = c
        .call::<SessionGet>(SessionGetParams { session_id: sid })
        .await
        .unwrap()
        .session;
    assert_eq!(s.status, SessionStatus::Idle);
    assert!(s.usage.tokens.is_some());
}

#[tokio::test(start_paused = true)]
async fn streaming_scripts_complete_with_full_text() {
    for name in [
        "long",
        "reasoning",
        "diff",
        "command",
        "plan",
        "subagent",
        "usage",
        "rate_limit",
        "config_change",
        "slow",
        "history",
    ] {
        let (_ts, mut c, sid) = session().await;
        let events = run_turn(&mut c, &sid, &format!("script: {name}\nhi")).await;
        assert_gapless(&events);
        let turn = turn_completed(&events);
        assert_eq!(turn.status, TurnStatus::Completed, "{name}");
        // Every item that started also completed, in this turn.
        for e in &events {
            if let EventPayload::ItemStarted(d) = &e.payload {
                assert!(
                    events.iter().any(|x| matches!(&x.payload, EventPayload::ItemCompleted(c) if c.item.id == d.item.id)),
                    "{name}: item never completed"
                );
                assert_eq!(d.item.turn_id, turn.id);
            }
        }
        // Delta text adds up to the final text.
        let mut acc: BTreeMap<_, String> = BTreeMap::new();
        for e in &events {
            if let EventPayload::ItemDelta(d) = &e.payload {
                acc.entry(d.item_id.clone()).or_default().push_str(&d.text);
            }
        }
        for item in completed_items(&events) {
            if let (Some(streamed), ItemBody::AgentMessage(m)) = (acc.get(&item.id), &item.body) {
                assert_eq!(streamed, &m.text, "{name}");
            }
        }
        match name {
            "command" => {
                let out = completed_items(&events)
                    .into_iter()
                    .find_map(|i| match i.body {
                        ItemBody::ToolCall(t) => Some(t),
                        _ => None,
                    });
                let t = out.unwrap();
                assert!(matches!(&t.content[0], ToolContent::Terminal(x) if !x.output.is_empty()));
                assert_eq!(turn.usage.tool_calls, Some(1));
            }
            "subagent" => {
                assert!(
                    completed_items(&events)
                        .iter()
                        .any(|i| i.parent_id.is_some())
                );
            }
            "rate_limit" => {
                assert!(
                    events
                        .iter()
                        .any(|e| e.event_type() == "rate_limit.updated")
                );
            }
            "usage" => {
                assert!(events.iter().any(|e| e.event_type() == "usage.updated"));
                assert!(turn.usage.cost.is_some());
            }
            "config_change" => {
                assert!(events.iter().any(|e| matches!(&e.payload, EventPayload::SessionUpdated(p) if p.config.as_ref().and_then(|c| c.model.as_deref()) == Some("mock-large"))));
            }
            "plan" => {
                assert!(events.iter().any(|e| e.event_type() == "item.updated"));
            }
            _ => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn permission_allow_and_deny() {
    let (_ts, mut c, sid) = session().await;
    start(&mut c, &sid, "script: permission").await;
    let events = c.until("request.opened").await.unwrap();
    let req = opened_request(&events).unwrap();
    assert!(req.item_id.is_some());
    // `waiting` arrives with the request, just before it.
    assert!(events.iter().any(|e| matches!(&e.payload, EventPayload::SessionUpdated(p) if p.status == Some(SessionStatus::Waiting))));
    let resolved = respond(
        &mut c,
        &sid,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap();
    assert_eq!(resolved.resolved_by.unwrap().client, "agentcode.test");
    let events = c.until("turn.completed").await.unwrap();
    assert!(agent_texts(&events).iter().any(|t| t.contains("removed")));
    let turn = turn_completed(&events);
    let d = turn.usage.duration_ms.unwrap();
    assert_eq!(d.total, d.working + d.waiting);

    // Declining counts as deny.
    start(&mut c, &sid, "script: permission").await;
    let events = c.until("request.opened").await.unwrap();
    let req = opened_request(&events).unwrap();
    respond(
        &mut c,
        &sid,
        &req.id,
        Resolution::Declined(Default::default()),
    )
    .await
    .unwrap();
    let events = c.until("turn.completed").await.unwrap();
    assert!(agent_texts(&events).iter().any(|t| t.contains("denied")));
    // Answering it again is invalid_state.
    let again = respond(
        &mut c,
        &sid,
        &req.id,
        Resolution::Declined(Default::default()),
    )
    .await
    .unwrap_err();
    assert_eq!(
        again.rpc().unwrap().code,
        ac_protocol::ErrorCode::INVALID_STATE
    );
}

#[tokio::test(start_paused = true)]
async fn question_and_wrong_resolution_kind() {
    let (_ts, mut c, sid) = session().await;
    start(&mut c, &sid, "script: question").await;
    let req = opened_request(&c.until("request.opened").await.unwrap()).unwrap();
    // An option answers permissions, not questions.
    let wrong = respond(
        &mut c,
        &sid,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "main".into(),
            note: None,
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(
        wrong.rpc().unwrap().code,
        ac_protocol::ErrorCode::INVALID_PARAMS
    );
    let mut answers = BTreeMap::new();
    answers.insert(
        "branch".to_owned(),
        Answer {
            option_ids: vec!["dev".into()],
            text: None,
        },
    );
    respond(
        &mut c,
        &sid,
        &req.id,
        Resolution::Answers(AnswersResolution { answers }),
    )
    .await
    .unwrap();
    let events = c.until("turn.completed").await.unwrap();
    assert!(agent_texts(&events).iter().any(|t| t.contains("dev")));
}

#[tokio::test(start_paused = true)]
async fn fail_and_interrupt_scripts() {
    let (_ts, mut c, sid) = session().await;
    let events = run_turn(&mut c, &sid, "script: fail").await;
    let turn = turn_completed(&events);
    assert_eq!(turn.status, TurnStatus::Failed);
    assert_eq!(turn.stop_reason, Some(StopReason::Error));

    start(&mut c, &sid, "script: interrupt").await;
    c.events_until(|e| matches!(&e.payload, EventPayload::ItemDelta(_)))
        .await
        .unwrap();
    let r = c
        .call::<TurnInterrupt>(TurnInterruptParams {
            session_id: sid.clone(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert!(r.turn_id.is_some());
    let events = c.until("turn.completed").await.unwrap();
    let turn = turn_completed(&events);
    assert_eq!(turn.status, TurnStatus::Interrupted);
    assert_eq!(turn.stop_reason, Some(StopReason::Interrupted));
    // Interrupting an idle session is not an error.
    let idle = c
        .call::<TurnInterrupt>(TurnInterruptParams {
            session_id: sid,
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert_eq!(idle.turn_id, None);
}
