//! Readers keep going on unknown values and treat `null` like absent.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use ac_protocol::driver::{DriverError, DriverEvent};
use ac_protocol::events::{Event, EventPayload, EventScope};
use ac_protocol::model::{
    Capabilities, ContentBlock, Item, ItemBody, Session, SessionConfig, ToolKind, Turn, Usage,
};
use serde_json::{Value, json};

const TS: &str = "2026-11-29T22:41:07.120Z";

fn session_json() -> Value {
    json!({
        "id": "ses_1", "project_id": "prj_1", "agent_id": "claude", "status": "idle",
        "workspace": {"mode": "in_place", "path": "/p"}, "created_at": TS, "updated_at": TS
    })
}

#[test]
fn unknown_event_type_keeps_the_envelope() {
    let v = json!({
        "scope": "session", "session_id": "ses_1", "seq": 99, "ts": TS,
        "type": "hologram.projected", "data": {"x": 1}, "extra": true
    });
    let e: Event = serde_json::from_value(v).unwrap();
    assert_eq!(e.seq, Some(99));
    assert_eq!(e.scope, EventScope::Session);
    assert_eq!(e.event_type(), "hologram.projected");
    assert!(!e.payload.is_known());
    assert_eq!(e.payload.durability(), None);
    let EventPayload::Unknown(u) = &e.payload else {
        panic!()
    };
    assert_eq!(u.fields["data"], json!({"x": 1}));
    // Written back unchanged, minus the unknown envelope field.
    let out = serde_json::to_value(&e).unwrap();
    assert_eq!(out["type"], "hologram.projected");
    assert_eq!(out["data"], json!({"x": 1}));
    assert_eq!(out["seq"], 99);
}

#[test]
fn unknown_event_scope_and_missing_data() {
    let v = json!({"scope": "galaxy", "ts": TS, "type": "sync.lost"});
    let e: Event = serde_json::from_value(v).unwrap();
    assert_eq!(e.scope, EventScope::Unknown("galaxy".into()));
    assert!(matches!(e.payload, EventPayload::SyncLost(_)));
    let v = json!({"scope": "session", "ts": TS, "type": "sync.lost", "data": null});
    let e: Event = serde_json::from_value(v).unwrap();
    assert!(matches!(e.payload, EventPayload::SyncLost(_)));
}

#[test]
fn known_event_type_with_bad_data_is_an_error() {
    let v = json!({"scope": "session", "ts": TS, "type": "item.delta", "data": {"text": 5}});
    assert!(serde_json::from_value::<Event>(v).is_err());
}

#[test]
fn unknown_item_kind_round_trips() {
    let v = json!({
        "id": "itm_1", "turn_id": "trn_1", "kind": "video", "status": "completed",
        "created_at": TS, "url": "file:///x.mp4", "frames": [1, 2]
    });
    let item: Item = serde_json::from_value(v.clone()).unwrap();
    let ItemBody::Unknown(u) = &item.body else {
        panic!("expected unknown")
    };
    assert_eq!(u.tag, "video");
    assert_eq!(u.fields["url"], "file:///x.mp4");
    assert_eq!(serde_json::to_value(&item).unwrap(), v);
}

#[test]
fn unknown_content_block_type() {
    let v = json!({
        "id": "itm_1", "turn_id": "trn_1", "kind": "user_message", "status": "completed",
        "created_at": TS,
        "content": [{"type": "text", "text": "hi"}, {"type": "audio", "seconds": 3}]
    });
    let item: Item = serde_json::from_value(v.clone()).unwrap();
    let ItemBody::UserMessage(m) = &item.body else {
        panic!()
    };
    assert!(matches!(m.content[0], ContentBlock::Text(_)));
    assert!(matches!(&m.content[1], ContentBlock::Unknown(u) if u.tag == "audio"));
    assert_eq!(serde_json::to_value(&item).unwrap(), v);

    let tool = json!({
        "id": "itm_2", "turn_id": "trn_1", "kind": "tool_call", "status": "in_progress",
        "created_at": TS, "tool": {"name": "x", "kind": "teleport"},
        "content": [{"type": "hologram"}], "locations": []
    });
    let item: Item = serde_json::from_value(tool.clone()).unwrap();
    let ItemBody::ToolCall(t) = &item.body else {
        panic!()
    };
    assert_eq!(t.tool.kind, ToolKind::Unknown("teleport".into()));
    assert_eq!(serde_json::to_value(&item).unwrap(), tool);
}

#[test]
fn unknown_open_enum_values() {
    let k: ToolKind = serde_json::from_value(json!("teleport")).unwrap();
    assert!(!k.is_known());
    assert_eq!(serde_json::to_value(&k).unwrap(), json!("teleport"));
    let mut v = session_json();
    v["status"] = json!("hibernating");
    v["capabilities"] = json!({"rewind": "time_travel", "usage": "per_token"});
    let s: Session = serde_json::from_value(v).unwrap();
    assert_eq!(s.status.as_str(), "hibernating");
    assert_eq!(s.capabilities.rewind.as_str(), "time_travel");
}

#[test]
fn unknown_fields_are_ignored() {
    let mut v = session_json();
    v["future_field"] = json!({"nested": [1, 2, 3]});
    v["workspace"]["future"] = json!(1);
    let s: Session = serde_json::from_value(v).unwrap();
    let out = serde_json::to_value(&s).unwrap();
    assert!(out.get("future_field").is_none());
}

#[test]
fn null_and_absent_are_equivalent() {
    let absent: Session = serde_json::from_value(session_json()).unwrap();
    let mut v = session_json();
    for k in [
        "title",
        "error",
        "archived",
        "config",
        "capabilities",
        "usage",
        "last_seq",
    ] {
        v[k] = Value::Null;
    }
    let nulls: Session = serde_json::from_value(v).unwrap();
    assert_eq!(absent, nulls);

    let a: Item = serde_json::from_value(json!({
        "id": "itm_1", "turn_id": "trn_1", "kind": "tool_call", "status": "completed",
        "created_at": TS, "tool": {"name": "x", "kind": "read"}
    }))
    .unwrap();
    let b: Item = serde_json::from_value(json!({
        "id": "itm_1", "turn_id": "trn_1", "kind": "tool_call", "status": "completed",
        "created_at": TS, "tool": {"name": "x", "kind": "read", "title": null},
        "parent_id": null, "completed_at": null, "content": null, "locations": null, "input": null
    }))
    .unwrap();
    assert_eq!(a, b);

    let caps: Capabilities =
        serde_json::from_value(json!({"steer": null, "permission_modes": null})).unwrap();
    assert_eq!(caps, Capabilities::default());
}

#[test]
fn none_is_omitted_on_output() {
    let s: Session = serde_json::from_value(session_json()).unwrap();
    let out = serde_json::to_value(&s).unwrap();
    assert!(out.get("title").is_none());
    assert!(out.get("error").is_none());
    assert_eq!(out["config"], json!({}));
    assert_eq!(serde_json::to_value(Usage::default()).unwrap(), json!({}));
    assert_eq!(
        serde_json::to_value(SessionConfig::default()).unwrap(),
        json!({})
    );
    let t: Turn = serde_json::from_value(json!({
        "id": "trn_1", "session_id": "ses_1", "index": 0, "status": "running", "started_at": TS
    }))
    .unwrap();
    let out = serde_json::to_value(&t).unwrap();
    for k in [
        "stop_reason",
        "completed_at",
        "checkpoint",
        "model",
        "error",
    ] {
        assert!(out.get(k).is_none(), "{k} written");
    }
}

#[test]
fn unknown_driver_event_and_error_code() {
    let e: DriverEvent =
        serde_json::from_value(json!({"type": "telepathy", "strength": 3})).unwrap();
    assert!(!e.is_known());
    assert_eq!(
        serde_json::to_value(&e).unwrap(),
        json!({"type": "telepathy", "strength": 3})
    );
    let err: DriverError =
        serde_json::from_value(json!({"code": "cosmic_ray", "message": "bit flip"})).unwrap();
    assert_eq!(
        err,
        DriverError::Other {
            code: "cosmic_ray".into(),
            message: "bit flip".into()
        }
    );
    let err: DriverError =
        serde_json::from_value(json!({"code": "unsupported", "capability": "steer"})).unwrap();
    assert_eq!(
        err,
        DriverError::Unsupported {
            capability: "steer".into()
        }
    );
}

#[test]
fn unknown_statuses_and_modes_keep_a_replay_parseable() {
    use ac_protocol::model::{ItemStatus, Request, RequestStatus, TurnStatus, WorkspaceMode};
    use ac_protocol::sync::SessionSubscribeResult;

    let item: Item = serde_json::from_value(json!({
        "id": "itm_1", "turn_id": "trn_1", "kind": "agent_message", "status": "paused",
        "created_at": TS, "text": "x"
    }))
    .unwrap();
    assert_eq!(item.status, ItemStatus::Unknown("paused".into()));
    assert!(
        !item.status.is_final(),
        "an unknown item status is not final"
    );

    let turn: Turn = serde_json::from_value(json!({
        "id": "trn_1", "session_id": "ses_1", "index": 3, "status": "suspended",
        "started_at": TS
    }))
    .unwrap();
    assert_eq!(turn.status, TurnStatus::Unknown("suspended".into()));

    let req: Request = serde_json::from_value(json!({
        "id": "req_1", "session_id": "ses_1", "kind": "permission", "liveness": "eternal",
        "status": "snoozed", "permission": {"title": "t", "options": []}, "created_at": TS,
        "resolution": {"type": "delegated", "to": "someone"}
    }))
    .unwrap();
    assert_eq!(req.status, RequestStatus::Unknown("snoozed".into()));
    assert!(!req.resolution.as_ref().unwrap().is_known());

    let mut v = session_json();
    v["workspace"] = json!({"mode": "container", "path": "/c", "image": "x"});
    let s: Session = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(s.workspace.path(), Some("/c"));
    assert_eq!(
        s.workspace.mode(),
        WorkspaceMode::Unknown("container".into())
    );
    assert_eq!(
        serde_json::to_value(&s).unwrap()["workspace"],
        v["workspace"]
    );

    // A replay with events carrying unknown values parses as a whole.
    let r: SessionSubscribeResult = serde_json::from_value(json!({
        "mode": "replay", "last_seq": 2, "in_flight": [],
        "events": [
            {"scope": "session", "session_id": "ses_1", "seq": 1, "ts": TS,
             "type": "checkpoint.created",
             "data": {"turn_id": "trn_1", "position": "middle", "checkpoint": "abc"}},
            {"scope": "session", "session_id": "ses_1", "seq": 2, "ts": TS,
             "type": "turn.started", "data": {"turn": {
                "id": "trn_2", "session_id": "ses_1", "index": 4, "status": "warming_up",
                "started_at": TS}}}
        ]
    }))
    .unwrap();
    assert_eq!(r.last_seq(), Some(2));

    let unknown_mode: SessionSubscribeResult =
        serde_json::from_value(json!({"mode": "diff", "last_seq": 9})).unwrap();
    assert!(!unknown_mode.is_known());
    assert_eq!(unknown_mode.last_seq(), Some(9));
}

#[test]
fn unknown_scope_grants_nothing() {
    use ac_protocol::model::{RequiredScope, Scope};
    let scopes: Vec<Scope> = serde_json::from_value(json!(["read", "superuser"])).unwrap();
    assert_eq!(scopes[1], Scope::Unknown("superuser".into()));
    assert!(RequiredScope::Read.is_satisfied_by(&scopes));
    assert!(!RequiredScope::Admin.is_satisfied_by(&scopes));
    assert!(!RequiredScope::Operate.is_satisfied_by(&scopes));
}

#[test]
fn unknown_mcp_transport_and_config_effect() {
    use ac_protocol::driver::{McpServer, OpenParams};
    use ac_protocol::model::ConfigEffect;
    let p: OpenParams = serde_json::from_value(json!({
        "agent_id": "claude", "cwd": "/p",
        "mcp_servers": [
            {"transport": "sse", "name": "a", "url": "http://localhost:1/sse"},
            {"transport": "websocket", "name": "b", "url": "ws://x"}
        ]
    }))
    .unwrap();
    assert!(matches!(p.mcp_servers[0], McpServer::Sse(_)));
    assert!(!p.mcp_servers[1].is_known());
    assert_eq!(p.mcp_servers[1].name(), Some("b"));
    let e: ConfigEffect = serde_json::from_value(json!("after_reboot")).unwrap();
    assert!(!e.is_known());
}

/// A preview's agent lists its own rules; from an older server (only the
/// boolean) or with `null`, the list is empty, and an empty list is not
/// written.
#[test]
fn a_preview_agent_lists_its_own_rules() {
    use ac_protocol::methods::{PermissionRuleEffect, ProjectConfigAgent};
    let old = json!({"id": "r", "file": ".agentcode/agents/r.md", "permission_rules": true});
    let a: ProjectConfigAgent = serde_json::from_value(old.clone()).unwrap();
    assert!(a.permission_rules && a.rules.is_empty());
    let mut with_null = old.clone();
    with_null["rules"] = Value::Null;
    let a: ProjectConfigAgent = serde_json::from_value(with_null).unwrap();
    assert!(a.rules.is_empty());
    assert_eq!(serde_json::to_value(&a).unwrap(), old);
    let mut new = old;
    new["rules"] = json!([{"file": ".agentcode/agents/r.md", "action": "execute",
                           "resource": "make*", "effect": "allow"}]);
    let a: ProjectConfigAgent = serde_json::from_value(new.clone()).unwrap();
    assert_eq!(a.rules[0].effect, PermissionRuleEffect::Allow);
    assert_eq!(serde_json::to_value(&a).unwrap(), new);
}

#[test]
fn error_data_that_does_not_fit_is_kept_raw() {
    use ac_protocol::error::ErrorObject;
    for data in [
        json!("plain string"),
        json!({"capability": 5}),
        json!([1, 2]),
    ] {
        let v = json!({"code": -32000, "message": "boom", "data": data});
        let e: ErrorObject = serde_json::from_value(v.clone()).unwrap();
        let d = e.data.as_ref().unwrap();
        assert_eq!(d.raw.as_ref(), Some(&data));
        assert!(d.capability.is_none());
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            v,
            "written back unchanged"
        );
    }
    let typed: ErrorObject = serde_json::from_value(
        json!({"code": -32005, "message": "x", "data": {"capability": "fork", "extra": 1}}),
    )
    .unwrap();
    let d = typed.data.as_ref().unwrap();
    assert_eq!(d.capability.as_deref(), Some("fork"));
    assert!(d.raw.is_none());
}

#[test]
fn config_values_of_a_later_kind_are_kept() {
    use ac_protocol::model::ConfigValue;
    let mut v = session_json();
    v["config"] = json!({"options": {
        "tools": ["read", "edit"], "limits": {"max": 3}, "verbose": true, "depth": 2
    }});
    let s: Session = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(
        s.config.options["tools"],
        ConfigValue::Other(json!(["read", "edit"]))
    );
    assert_eq!(s.config.options["depth"], ConfigValue::Number(2.0));
    assert_eq!(serde_json::to_value(&s).unwrap()["config"], v["config"]);
}
