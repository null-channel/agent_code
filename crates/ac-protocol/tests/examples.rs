//! The JSON examples in docs/protocol.md parse into the crate's types.
//!
//! Examples are copied with JSONC comments removed. Where the doc uses a
//! placeholder that is not valid JSON or not a valid value (`"..."` for a
//! timestamp, `{ ... }` for an object), a concrete value is substituted and
//! the substitution is noted next to it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use ac_protocol::PROTOCOL_VERSION;
use ac_protocol::events::{Event, EventPayload};
use ac_protocol::jsonrpc::{Message, parse_params};
use ac_protocol::methods::{
    ClientCall, InitializeParams, InitializeResult, RequestRespondParams, TurnStartParams,
    TurnStartResult,
};
use ac_protocol::model::ClientKind;
use ac_protocol::model::{
    Billing, ContentBlock, CostSource, Item, ItemBody, PermissionOptionKind, Request, RequestBody,
    Resolution, Session, SessionStatus, StopReason, ToolKind, Turn, Usage, Workspace,
};
use ac_protocol::sync::SessionSubscribeResult;
use serde_json::{Value, json};

const TS: &str = "2026-11-29T22:41:07.120Z";

fn parse_message(s: &str) -> Message {
    let v: Value = serde_json::from_str(s).unwrap();
    Message::from_value(v).unwrap()
}

#[test]
fn initialize_exchange() {
    let req = parse_message(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
  "protocol":1,
  "client":{"name":"agentcode.nvim","version":"0.1.0","kind":"editor"},
  "token":"act_...",
  "capabilities":{}}}"#,
    );
    let Message::Request(req) = req else {
        panic!("not a request")
    };
    let call = ClientCall::parse(&req.method, req.params.clone()).unwrap();
    let ClientCall::Initialize(p) = call else {
        panic!("wrong method")
    };
    assert_eq!(p.protocol, PROTOCOL_VERSION);
    assert_eq!(p.client.kind, ClientKind::Editor);
    assert_eq!(p.token.as_deref(), Some("act_..."));
    let _: InitializeParams = parse_params(req.params).unwrap();

    // `srv_...` is a valid id: only the prefix is checked.
    let resp = parse_message(
        r#"{"jsonrpc":"2.0","id":1,"result":{
  "protocol":1,
  "server":{"id":"srv_...","name":"devbox","version":"0.1.0"},
  "scopes":["read","operate"],
  "capabilities":{"workspace":{"checkpoints":true,"worktrees":true}}}}"#,
    );
    let Message::Response(resp) = resp else {
        panic!("not a response")
    };
    let r: InitializeResult = resp.into_typed().unwrap();
    assert_eq!(r.server.name, "devbox");
    assert!(r.capabilities.workspace.worktrees);
}

#[test]
fn session_example() {
    // Substituted: "capabilities": { ... } and "usage": { ... } by real
    // objects, and the "..." timestamps.
    let v = json!({
      "id": "ses_...",
      "project_id": "prj_...",
      "agent_id": "claude",
      "title": "Fix flaky retry test",
      "status": "idle",
      "workspace": {"mode": "in_place", "path": "/home/me/code/app"},
      "config": {"model": "claude-opus-5-5", "effort": "high", "permission_mode": "ask"},
      "capabilities": {"resume": true, "steer": true, "rewind": "conversation_and_files",
                       "usage": "per_model", "permission_modes": ["ask", "plan"]},
      "usage": {"tokens": {"input": 1, "output": 2}},
      "last_seq": 412,
      "created_at": TS, "updated_at": TS
    });
    let s: Session = serde_json::from_value(v).unwrap();
    assert_eq!(s.status, SessionStatus::Idle);
    assert_eq!(s.last_seq, 412);
    assert!(s.capabilities.steer);

    let wt: Workspace = serde_json::from_value(
        json!({"mode":"worktree","path":"/w","branch":"agent/fix","base_ref":"main"}),
    )
    .unwrap();
    assert_eq!(wt.path(), Some("/w"));
}

#[test]
fn turn_example() {
    // Substituted: timestamps, "usage": { ... }, and the checkpoint ids.
    let v = json!({
      "id": "trn_...", "session_id": "ses_...", "index": 7,
      "status": "completed",
      "stop_reason": "end_turn",
      "started_at": TS, "completed_at": TS,
      "usage": {},
      "checkpoint": {"before": "9f2c01", "after": "a1b2c3"}
    });
    let t: Turn = serde_json::from_value(v).unwrap();
    assert_eq!(t.stop_reason, Some(StopReason::EndTurn));
    // The doc says the checkpoint is null when the project is not a git
    // repository; null and absent are the same.
    let mut v2 = serde_json::to_value(&t).unwrap();
    v2["checkpoint"] = Value::Null;
    let t2: Turn = serde_json::from_value(v2).unwrap();
    assert!(t2.checkpoint.is_none());
}

#[test]
fn item_example() {
    // The doc shows only the common fields; a tool_call also needs `tool`
    // (input, content and locations default to empty).
    let v = json!({
      "id": "itm_...", "turn_id": "trn_...",
      "parent_id": null,
      "kind": "tool_call",
      "status": "completed",
      "created_at": TS, "completed_at": TS,
      "tool": {"name": "grep", "kind": "search", "title": "grep retry_test"}
    });
    let item: Item = serde_json::from_value(v).unwrap();
    let ItemBody::ToolCall(call) = &item.body else {
        panic!("not a tool call")
    };
    assert_eq!(call.tool.kind, ToolKind::Search);
    assert!(item.parent_id.is_none());
}

#[test]
fn request_example() {
    // Added: `created_at`, which the crate requires and the doc omits.
    let v = json!({
      "id": "req_...", "session_id": "ses_...", "turn_id": "trn_...",
      "item_id": "itm_...",
      "kind": "permission",
      "liveness": "live",
      "status": "open",
      "permission": {
        "title": "Run `cargo test -p ac-store`",
        "options": [
          {"id": "o1", "label": "Allow once",         "kind": "allow_once"},
          {"id": "o2", "label": "Allow for session",  "kind": "allow_session"},
          {"id": "o3", "label": "Always allow",       "kind": "allow_always"},
          {"id": "o4", "label": "Deny",               "kind": "deny"}
        ]
      },
      "resolution": null,
      "resolved_by": null,
      "created_at": TS
    });
    let r: Request = serde_json::from_value(v).unwrap();
    let RequestBody::Permission(p) = &r.body else {
        panic!("not a permission")
    };
    assert_eq!(p.permission.options[3].kind, PermissionOptionKind::Deny);

    // Changed since the doc was written: resolutions are tagged by `type`.
    let opt: Resolution =
        serde_json::from_value(json!({"type": "option", "option_id": "o1", "note": "ok"})).unwrap();
    assert!(matches!(opt, Resolution::Option(_)));
    let ans: Resolution = serde_json::from_value(
        json!({"type": "answers", "answers": {"q1": {"option_ids": ["a"]}}}),
    )
    .unwrap();
    assert!(matches!(ans, Resolution::Answers(_)));
    let dec: Resolution = serde_json::from_value(json!({"type": "declined"})).unwrap();
    assert!(matches!(dec, Resolution::Declined(_)));
}

#[test]
fn usage_example() {
    let v = json!({
      "tokens": {"input": 18234, "output": 2210, "cache_read": 150112,
                 "cache_write": 0, "reasoning": 640},
      "cost": {"amount": 0.0421, "currency": "USD", "source": "reported"},
      "billing": "metered",
      "context": {"used": 48211, "size": 1000000},
      "duration_ms": {"total": 81234, "working": 61234, "waiting": 20000},
      "tool_calls": 14,
      "changes": {"files": 3, "added": 41, "removed": 12}
    });
    let u: Usage = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(u.cost.as_ref().unwrap().source, CostSource::Reported);
    assert_eq!(u.billing, Some(Billing::Metered));
    assert_eq!(serde_json::to_value(&u).unwrap(), v);
}

#[test]
fn event_notification_example() {
    // Substituted: "data":{"item":{}} by a complete item; a known event type
    // with malformed data is an error by design.
    let text = format!(
        r#"{{"jsonrpc":"2.0","method":"event","params":{{
  "scope":"session","session_id":"ses_...","seq":413,
  "ts":"2026-11-29T22:41:07.120Z","type":"item.completed","data":{{"item":{{
    "id":"itm_1","turn_id":"trn_1","kind":"agent_message","status":"completed",
    "created_at":"{TS}","text":"done"}}}}}}}}"#
    );
    let Message::Notification(n) = parse_message(&text) else {
        panic!("not a notification")
    };
    assert_eq!(n.method, "event");
    let e: Event = parse_params(n.params).unwrap();
    assert_eq!(e.seq, Some(413));
    assert!(matches!(e.payload, EventPayload::ItemCompleted(_)));
    assert_eq!(e.ts.to_string(), TS);
}

#[test]
fn subscribe_examples() {
    let r: SessionSubscribeResult =
        serde_json::from_value(json!({"mode": "replay", "events": [], "last_seq": 413})).unwrap();
    assert_eq!(r.last_seq(), Some(413));
    // Substituted: the session object and the empty lists.
    let session = json!({
      "id": "ses_1", "project_id": "prj_1", "agent_id": "claude", "status": "running",
      "workspace": {"mode": "in_place", "path": "/p"}, "created_at": TS, "updated_at": TS
    });
    let r: SessionSubscribeResult = serde_json::from_value(json!({
      "mode": "snapshot", "session": session, "turns": [], "items": [],
      "requests": [], "in_flight": [], "last_seq": 413, "has_older": true
    }))
    .unwrap();
    let SessionSubscribeResult::Snapshot(s) = r else {
        panic!("not a snapshot")
    };
    assert!(s.has_older);
}

#[test]
fn turn_walkthrough_calls() {
    let p: TurnStartParams = serde_json::from_value(json!({
        "session_id": "ses_1",
        "input": [{"type": "text", "text": "why does retry_test flake?"}]
    }))
    .unwrap();
    assert!(matches!(&p.input[0], ContentBlock::Text(t) if t.text.contains("flake")));
    let r: TurnStartResult = serde_json::from_value(json!({"turn_id": "trn_8"})).unwrap();
    assert_eq!(r.turn_id.as_str(), "trn_8");
    // Changed since the doc was written: the resolution is nested and tagged.
    let rr: RequestRespondParams = serde_json::from_value(json!({
        "session_id": "ses_1", "request_id": "req_1",
        "resolution": {"type": "option", "option_id": "o1"}
    }))
    .unwrap();
    assert!(matches!(rr.resolution, Resolution::Option(ref o) if o.option_id == "o1"));
}
