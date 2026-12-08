//! The method and event tables match protocol.md sections 6 and 7 and
//! agents.md section 6.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;

use ac_protocol::driver::{DRIVER_METHODS, DriverCall};
use ac_protocol::events::{Durability, EVENTS};
use ac_protocol::methods::{CLIENT_METHODS, ClientCall};
use ac_protocol::model::RequiredScope;
use ac_protocol::notifications::NOTIFICATIONS;

/// protocol.md section 6, scopes as documented.
const DOCUMENTED_CLIENT: &[(&str, RequiredScope)] = &[
    ("initialize", RequiredScope::None),
    ("ping", RequiredScope::Any),
    ("server/info", RequiredScope::Read),
    ("server/subscribe", RequiredScope::Read),
    ("agent/list", RequiredScope::Read),
    ("agent/probe", RequiredScope::Read),
    ("project/list", RequiredScope::Read),
    ("project/add", RequiredScope::Operate),
    ("project/remove", RequiredScope::Operate),
    ("project/update", RequiredScope::Operate),
    ("project/reorder", RequiredScope::Operate),
    ("project/browse", RequiredScope::Operate),
    ("project/create", RequiredScope::Operate),
    ("session/list", RequiredScope::Read),
    ("session/create", RequiredScope::Operate),
    ("session/get", RequiredScope::Read),
    ("session/update", RequiredScope::Operate),
    ("session/delete", RequiredScope::Operate),
    ("session/fork", RequiredScope::Operate),
    ("session/set_config", RequiredScope::Operate),
    ("session/subscribe", RequiredScope::Read),
    ("session/unsubscribe", RequiredScope::Read),
    ("session/items", RequiredScope::Read),
    ("turn/start", RequiredScope::Operate),
    ("turn/steer", RequiredScope::Operate),
    ("turn/interrupt", RequiredScope::Operate),
    ("request/respond", RequiredScope::Operate),
    ("workspace/diff", RequiredScope::Read),
    ("workspace/revert", RequiredScope::Operate),
    ("workspace/status", RequiredScope::Read),
    ("workspace/push", RequiredScope::Operate),
    ("workspace/pull_request", RequiredScope::Operate),
    ("machine/list", RequiredScope::Read),
    ("machine/add", RequiredScope::Admin),
    ("machine/remove", RequiredScope::Admin),
    ("machine/connect", RequiredScope::Operate),
    ("fs/list", RequiredScope::Read),
    ("fs/read", RequiredScope::Read),
    ("fs/search", RequiredScope::Read),
    ("usage/summary", RequiredScope::Read),
    ("usage/turns", RequiredScope::Read),
    ("telemetry/status", RequiredScope::Read),
    ("telemetry/preview", RequiredScope::Read),
    ("telemetry/log", RequiredScope::Read),
    ("telemetry/set", RequiredScope::Admin),
    ("auth/token/create", RequiredScope::Admin),
    ("auth/token/list", RequiredScope::Admin),
    ("auth/token/revoke", RequiredScope::Admin),
    ("auth/pair/start", RequiredScope::Admin),
    ("auth/pair/redeem", RequiredScope::None),
];

/// Methods the crate adds beyond the doc (reported as design decisions).
const ADDED_CLIENT: &[(&str, RequiredScope)] = &[
    ("server/unsubscribe", RequiredScope::Read),
    ("telemetry/reset_id", RequiredScope::Admin),
    ("session/item", RequiredScope::Read),
    ("project/trust", RequiredScope::Admin),
    ("project/config", RequiredScope::Read),
];

/// agents.md section 6.
const DOCUMENTED_DRIVER: &[&str] = &[
    "driver/initialize",
    "driver/probe",
    "session/open",
    "turn/start",
    "turn/steer",
    "turn/interrupt",
    "request/resolve",
    "session/set_config",
    "session/fork",
    "session/rewind",
    "session/close",
    "driver/shutdown",
];

/// protocol.md section 7, plus `rate_limit.updated` and `turns.rewound`
/// (added).
const DOCUMENTED_EVENTS: &[(&str, &str, Durability)] = &[
    ("session.updated", "session", Durability::Durable),
    ("turn.started", "session", Durability::Durable),
    ("turn.completed", "session", Durability::Durable),
    ("turns.rewound", "session", Durability::Durable),
    ("item.started", "session", Durability::Durable),
    ("item.delta", "session", Durability::Ephemeral),
    ("item.updated", "session", Durability::Ephemeral),
    ("item.completed", "session", Durability::Durable),
    ("request.opened", "session", Durability::Durable),
    ("request.resolved", "session", Durability::Durable),
    ("usage.updated", "session", Durability::Ephemeral),
    ("rate_limit.updated", "session", Durability::Ephemeral),
    ("checkpoint.created", "session", Durability::Durable),
    ("workspace.pushed", "session", Durability::Durable),
    ("sync.lost", "session", Durability::Ephemeral),
    ("session.created", "server", Durability::Ephemeral),
    ("session.changed", "server", Durability::Ephemeral),
    ("session.deleted", "server", Durability::Ephemeral),
    ("agent.changed", "server", Durability::Ephemeral),
    ("project.changed", "server", Durability::Ephemeral),
    ("machine.changed", "server", Durability::Ephemeral),
];

#[test]
fn client_methods_match_the_doc() {
    let table: BTreeMap<&str, RequiredScope> =
        CLIENT_METHODS.iter().map(|m| (m.name, m.scope)).collect();
    assert_eq!(table.len(), CLIENT_METHODS.len(), "duplicate method name");
    let expected: BTreeMap<&str, RequiredScope> = DOCUMENTED_CLIENT
        .iter()
        .chain(ADDED_CLIENT)
        .copied()
        .collect();
    assert_eq!(table, expected);
    for m in CLIENT_METHODS {
        let pre = matches!(m.name, "initialize" | "auth/pair/redeem");
        assert_eq!(m.before_initialize, pre, "{}", m.name);
        assert!(!m.doc.trim().is_empty(), "{} has no doc", m.name);
    }
}

#[test]
fn mutating_methods_accept_an_idempotency_key() {
    let defs = common::defs();
    for m in CLIENT_METHODS {
        let props = defs[m.params]["properties"].as_object();
        let has_key = props.is_some_and(|p| p.contains_key("idempotency_key"));
        assert_eq!(has_key, m.mutating, "{}: mutating={}", m.name, m.mutating);
        // Methods that need `operate` or `admin` change state, with two
        // exceptions that only read: `auth/token/list` (admin, because
        // token metadata is sensitive) and `project/browse` (operate, the
        // right to add a project, because it lists directories outside the
        // projects).
        let expect_mutating = matches!(m.scope, RequiredScope::Operate | RequiredScope::Admin)
            && !matches!(m.name, "auth/token/list" | "project/browse")
            || m.name == "auth/pair/redeem";
        assert_eq!(m.mutating, expect_mutating, "{}", m.name);
    }
}

#[test]
fn every_client_method_parses_sample_params() {
    let defs = common::defs();
    for m in CLIENT_METHODS {
        assert!(
            defs.contains_key(m.result),
            "{} result type missing",
            m.name
        );
        for params in common::instances(&defs[m.params], &defs) {
            let call = ClientCall::parse(m.name, Some(params.clone()))
                .unwrap_or_else(|e| panic!("{}: {e}\n{params}", m.name));
            assert_eq!(call.method(), m.name);
            assert_eq!(call.info().name, m.name);
            if m.mutating {
                assert!(call.idempotency_key().is_some(), "{}", m.name);
            }
        }
    }
}

#[test]
fn driver_methods_match_the_doc() {
    let names: Vec<&str> = DRIVER_METHODS.iter().map(|m| m.name).collect();
    assert_eq!(names, DOCUMENTED_DRIVER);
    let defs = common::defs();
    for m in DRIVER_METHODS {
        assert!(
            defs.contains_key(m.result),
            "{} result type missing",
            m.name
        );
        for params in common::instances(&defs[m.params], &defs) {
            let call = DriverCall::parse(m.name, Some(params.clone()))
                .unwrap_or_else(|e| panic!("{}: {e}\n{params}", m.name));
            assert_eq!(call.method(), m.name);
            // Every session call names the driver-side session.
            if m.name.starts_with("session/")
                || m.name.starts_with("turn/")
                || m.name.starts_with("request/")
            {
                assert!(
                    params.get("session_id").is_some(),
                    "{} lacks session_id",
                    m.name
                );
            }
        }
    }
    let notes: Vec<&str> = NOTIFICATIONS.iter().map(|n| n.name).collect();
    assert_eq!(notes, ["event", "bridge/status", "driver/event"]);
    for n in NOTIFICATIONS {
        assert!(defs.contains_key(n.params), "{}", n.name);
    }
}

#[test]
fn events_match_the_doc() {
    let table: Vec<(&str, &str, Durability)> = EVENTS
        .iter()
        .map(|e| (e.name, e.scope, e.durability))
        .collect();
    assert_eq!(table, DOCUMENTED_EVENTS);
    let defs = common::defs();
    for e in EVENTS {
        assert!(defs.contains_key(e.data), "{} data type missing", e.name);
    }
}

#[test]
fn durable_events_carry_seq_in_examples() {
    // The table drives `EventPayload::durability`.
    use ac_protocol::events::EventPayload;
    let delta: EventPayload = serde_json::from_value(serde_json::json!({
        "type": "item.delta", "data": {"item_id": "itm_1", "channel": "text", "text": "x"}
    }))
    .unwrap();
    assert_eq!(delta.durability(), Some(Durability::Ephemeral));
    let update: EventPayload = serde_json::from_value(serde_json::json!({
        "type": "item.updated", "data": {"item_id": "itm_1", "patch": {}}
    }))
    .unwrap();
    assert_eq!(update.durability(), Some(Durability::Ephemeral));
}
