//! Turns on the fake app-server: item mapping, requests, usage, unknown
//! messages, failures and a crash in the middle of a turn.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::atomic::Ordering;

use ac_protocol::driver::{DriverError, DriverEvent, DriverItem};
use ac_protocol::model::{
    Answer, AnswersResolution, ItemBody, ItemStatus, NoticeCode, OptionResolution, PlanEntryStatus,
    RequestBody, Resolution, StopReason, ToolContent, ToolKind, Usage,
};
use common::{driver, open_params, open_with, text};
use pretty_assertions::assert_eq;
use serde_json::json;

fn completed(events: &[DriverEvent]) -> Vec<DriverItem> {
    events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::ItemCompleted(c) => Some(c.item.clone()),
            _ => None,
        })
        .collect()
}

fn turn_end(events: &[DriverEvent]) -> (StopReason, Option<Usage>, Option<String>) {
    match events.last() {
        Some(DriverEvent::TurnCompleted(t)) => {
            (t.stop_reason.clone(), t.usage.clone(), t.error.clone())
        }
        other => panic!("not a turn end: {other:?}"),
    }
}

#[tokio::test]
async fn maps_every_item_kind() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    s.validator.start_turn_called();
    s.s().start_turn(text("transcript: tools")).await.unwrap();
    let before = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await;
    let Some(DriverEvent::RequestOpened(req)) = before.last() else {
        panic!()
    };
    let RequestBody::Permission(p) = &req.request.body else {
        panic!("not a permission")
    };
    assert_eq!(p.permission.title, "Edit 2 files");
    assert_eq!(req.request.item_id.as_deref(), Some("call_patch"));
    let id = req.request.id.clone();
    s.resolve(
        &id,
        Resolution::Option(OptionResolution {
            option_id: "accept_session".into(),
            note: None,
        }),
    )
    .await;
    let rest = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    let all: Vec<DriverEvent> = before.into_iter().chain(rest.iter().cloned()).collect();
    assert_eq!(
        world.calls("<response>"),
        vec![json!({"decision": "acceptForSession"})]
    );

    let items = completed(&all);
    let by_id = |id: &str| items.iter().find(|i| i.id == id).cloned().unwrap();
    let ItemBody::Reasoning(r) = by_id("rs-1").body else {
        panic!()
    };
    assert_eq!(r.text, "**Looking** at the tests\n\nThen the fix");
    assert!(r.summarized);

    let ItemBody::ToolCall(cmd) = by_id("call_cmd").body else {
        panic!()
    };
    assert_eq!(cmd.tool.kind, ToolKind::Search);
    let ToolContent::Terminal(term) = &cmd.content[0] else {
        panic!()
    };
    assert_eq!(term.output, "src/lib.rs:3:fn parse()\n");
    assert_eq!(term.exit_code, Some(0));

    let patch = by_id("call_patch");
    assert_eq!(patch.status, ItemStatus::Completed);
    let ItemBody::ToolCall(patch) = patch.body else {
        panic!()
    };
    assert_eq!(patch.tool.kind, ToolKind::Edit);
    let diffs: Vec<(String, u32, u32)> = patch
        .content
        .iter()
        .filter_map(|c| match c {
            ToolContent::Diff(d) => Some((d.path.clone(), d.added, d.removed)),
            _ => None,
        })
        .collect();
    assert_eq!(
        diffs,
        vec![("src/lib.rs".into(), 1, 1), ("src/new.rs".into(), 1, 0)]
    );

    let ItemBody::ToolCall(mcp) = by_id("call_mcp").body else {
        panic!()
    };
    assert_eq!(mcp.tool.kind, ToolKind::Mcp);
    assert_eq!(mcp.tool.name, "github/create_issue");
    assert_eq!(mcp.content, vec![ToolContent::text("Created #12")]);

    let ItemBody::ToolCall(ws) = by_id("ws-1").body else {
        panic!()
    };
    assert_eq!(ws.tool.kind, ToolKind::Fetch);

    let notices: Vec<NoticeCode> = items
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::Notice(n) => Some(n.code.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices,
        vec![NoticeCode::Compaction, NoticeCode::ModelRerouted]
    );

    // The plan item was updated and completed before the turn ended.
    let plan = items
        .iter()
        .find(|i| matches!(i.body, ItemBody::Plan(_)))
        .unwrap();
    assert_eq!(plan.status, ItemStatus::Completed);
    let ItemBody::Plan(p) = &plan.body else {
        panic!()
    };
    assert!(
        p.entries
            .iter()
            .all(|e| e.status == PlanEntryStatus::Completed)
    );

    let ItemBody::AgentMessage(m) = by_id("msg-final").body else {
        panic!()
    };
    assert_eq!(m.text, "Fixed.");

    let limits = all
        .iter()
        .filter(|e| matches!(e, DriverEvent::RateLimit(_)))
        .count();
    assert_eq!(limits, 2);

    let (stop, usage, _) = turn_end(&all);
    assert_eq!(stop, StopReason::EndTurn);
    let usage = usage.unwrap();
    let t = usage.tokens.unwrap();
    // Two model calls: 7000 input of which 2500 cached, 180 output.
    assert_eq!(t.input, Some(4500));
    assert_eq!(t.cache_read, Some(2500));
    assert_eq!(t.output, Some(180));
    assert_eq!(t.reasoning, Some(80));
    assert_eq!(usage.context.map(|c| c.size), Some(200_000));
    assert_eq!(
        usage.billing,
        Some(ac_protocol::model::Billing::Subscription)
    );
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn usage_is_per_turn_across_turns() {
    let (d, _world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let mut outputs = Vec::new();
    for _ in 0..3 {
        let events = s.turn(text("transcript: plain")).await;
        let (_, usage, _) = turn_end(&events);
        let t = usage.unwrap().tokens.unwrap();
        outputs.push((t.input, t.cache_read, t.output));
    }
    // The fake reports thread totals (1000, 2000, 3000 input); each turn is
    // one model call's worth.
    assert_eq!(outputs, vec![(Some(800), Some(200), Some(50)); 3]);
    // The tools turn after them counts only its own two calls.
    let events = s.turn(text("transcript: tools")).await;
    let (_, usage, _) = turn_end(&events);
    assert_eq!(usage.unwrap().tokens.unwrap().output, Some(180));
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn unknown_messages_are_tolerated() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let events = s.turn(text("transcript: unknown")).await;
    let (stop, usage, _) = turn_end(&events);
    assert_eq!(stop, StopReason::EndTurn);
    // The other thread's usage was not counted.
    assert_eq!(usage, None);
    let items = completed(&events);
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, vec!["holo-1", "msg-1"]);
    let ItemBody::ToolCall(t) = &items[0].body else {
        panic!()
    };
    assert_eq!(
        (t.tool.name.as_str(), &t.tool.kind),
        ("hologram", &ToolKind::Other)
    );
    let ItemBody::AgentMessage(m) = &items[1].body else {
        panic!()
    };
    assert_eq!(m.text, "Still here.");
    // Both unknown server requests were answered (with errors), not opened.
    assert_eq!(world.calls("<response>").len(), 2);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, DriverEvent::RequestOpened(_)))
    );
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn a_failed_turn_reports_its_error() {
    let (d, _world) = driver();
    let mut s = open_with(&d, open_params()).await;
    let events = s.turn(text("transcript: failed")).await;
    let (stop, _, error) = turn_end(&events);
    assert_eq!(stop, StopReason::Error);
    assert_eq!(error.as_deref(), Some("You've hit your usage limit."));
    let retry = completed(&events)
        .into_iter()
        .any(|i| matches!(i.body, ItemBody::Notice(ref n) if n.code == NoticeCode::Retry));
    assert!(retry);
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn a_child_that_exits_mid_turn_is_one_fatal() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    s.validator.start_turn_called();
    s.s().start_turn(text("transcript: crash")).await.unwrap();
    let events = s.until(|e| matches!(e, DriverEvent::Fatal(_))).await;
    let DriverEvent::Fatal(f) = events.last().unwrap() else {
        panic!()
    };
    assert!(
        matches!(f.error, DriverError::Crashed { .. }),
        "{:?}",
        f.error
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, DriverEvent::TurnCompleted(_)))
    );
    // Nothing follows, and calls report the crash.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(s.rx.try_recv().is_err());
    let r = s.s().start_turn(text("hello")).await;
    assert!(matches!(r, Err(DriverError::Crashed { .. })), "{r:?}");
    assert!(s.s().interrupt().await.is_ok());
    assert_eq!(world.kills.load(Ordering::SeqCst), 1);
    let violations = s.finish().await;
    assert_eq!(violations, vec![]);
}

#[tokio::test]
async fn interrupting_withdraws_a_pending_approval() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    s.validator.start_turn_called();
    s.s()
        .start_turn(text("transcript: permission"))
        .await
        .unwrap();
    let events = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await;
    let Some(DriverEvent::RequestOpened(r)) = events.last() else {
        panic!()
    };
    let id = r.request.id.clone();
    let RequestBody::Permission(p) = &r.request.body else {
        panic!()
    };
    let options: Vec<&str> = p.permission.options.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(
        options,
        [
            "accept",
            "accept_session",
            "accept_always",
            "decline",
            "cancel"
        ]
    );
    s.s().interrupt().await.unwrap();
    let rest = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert!(
        rest.iter()
            .any(|e| matches!(e, DriverEvent::RequestWithdrawn(w) if w.request_id == id))
    );
    assert_eq!(turn_end(&rest).0, StopReason::Interrupted);
    // The command item was cancelled, not left open.
    let cmd = completed(&rest)
        .into_iter()
        .find(|i| i.id == "cmd-1")
        .unwrap();
    assert_eq!(cmd.status, ItemStatus::Cancelled);
    let late = s
        .s()
        .resolve_request(&id, Resolution::Declined(Default::default()))
        .await;
    assert!(
        matches!(late, Err(DriverError::NotFound { .. })),
        "{late:?}"
    );
    assert_eq!(world.calls("turn/interrupt").len(), 1);
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn question_answers_reach_codex_as_labels() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    s.validator.start_turn_called();
    s.s()
        .start_turn(text("transcript: question"))
        .await
        .unwrap();
    let events = s
        .until(|e| matches!(e, DriverEvent::RequestOpened(_)))
        .await;
    let Some(DriverEvent::RequestOpened(r)) = events.last() else {
        panic!()
    };
    let id = r.request.id.clone();
    let answers = [
        (
            "branch".to_owned(),
            Answer {
                option_ids: vec!["1".into()],
                text: None,
            },
        ),
        (
            "note".to_owned(),
            Answer {
                option_ids: vec![],
                text: Some("ship it".into()),
            },
        ),
    ]
    .into_iter()
    .collect();
    s.resolve(&id, Resolution::Answers(AnswersResolution { answers }))
        .await;
    s.until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert_eq!(
        world.calls("<response>"),
        vec![json!({"answers": {"branch": {"answers": ["release"]},
                                "note": {"answers": ["ship it"]}}})]
    );
    assert_eq!(s.finish().await, vec![]);
}

#[tokio::test]
async fn dropping_a_session_stops_the_app_server() {
    let (d, world) = driver();
    let mut s = open_with(&d, open_params()).await;
    s.validator.start_turn_called();
    s.s().start_turn(text("transcript: long")).await.unwrap();
    drop(s.session.take());
    assert_eq!(world.kills.load(Ordering::SeqCst), 1);
}
