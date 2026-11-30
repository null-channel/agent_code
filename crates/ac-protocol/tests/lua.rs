//! Lua tolerance: Neovim's JSON encoder writes an empty Lua table as `[]`
//! (`vim.json.encode({})` is `[]`; only `vim.empty_dict()` gives `{}`), so an
//! empty array where an object is expected must read as an empty or default
//! object: for method params as a whole and for every field whose type
//! accepts `{}`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::driver::DriverCall;
use ac_protocol::methods::{CLIENT_METHODS, ClientCall, ClientCapabilities};
use ac_protocol::model::Resolution;
use common::Fill;
use serde_json::{Value, json};

/// Every method whose params have no required field accepts `"params": []`.
#[test]
fn empty_array_params_read_as_empty_object() {
    let defs = common::defs();
    let mut checked = 0;
    for m in CLIENT_METHODS {
        if common::required_of(&defs[m.params]).is_empty() {
            checked += 1;
            ClientCall::parse(m.name, Some(json!([])))
                .unwrap_or_else(|e| panic!("{}: {e}", m.name));
        }
    }
    for m in ac_protocol::driver::DRIVER_METHODS {
        if common::required_of(&defs[m.params]).is_empty() {
            checked += 1;
            DriverCall::parse(m.name, Some(json!([])))
                .unwrap_or_else(|e| panic!("{}: {e}", m.name));
        }
    }
    assert!(checked > 15, "only {checked} methods checked");
    // Positional params are still refused.
    assert!(ClientCall::parse("session/list", Some(json!([1]))).is_err());
}

/// For every type and every property whose type accepts `{}`, `[]` parses
/// to the same value.
#[test]
fn every_object_field_accepts_an_empty_array() {
    let defs = common::defs();
    let registry = common::registry();
    let mut failures = Vec::new();
    let mut checked = 0;
    for (name, schema) in &defs {
        let rt = registry[name.as_str()];
        for (inst, parts) in common::instances_with(schema, &defs, Fill::Min) {
            if !inst.is_object() {
                continue;
            }
            for (key, (prop, _)) in common::properties_of(&parts, &defs) {
                // Opaque values, and values whose schema admits no object
                // (`ConfigValue` keeps any JSON as `Other`), are not objects.
                if common::is_opaque(&prop) || !admits_object(&prop, &defs) {
                    continue;
                }
                let mut with_object = inst.clone();
                with_object[&key] = json!({});
                let Ok((expected, _)) = rt(&with_object) else {
                    continue;
                };
                checked += 1;
                let mut with_array = inst.clone();
                with_array[&key] = json!([]);
                match rt(&with_array) {
                    Ok((got, _)) if got == expected => {}
                    Ok((got, _)) => failures.push(format!(
                        "{name}.{key}: `[]` parsed differently from `{{}}`: {got} vs {expected}"
                    )),
                    Err(e) => failures.push(format!("{name}.{key}: `[]` refused: {e}")),
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(checked > 50, "only {checked} fields checked");
}

/// True when a schema can describe a JSON object.
fn admits_object(s: &Value, defs: &serde_json::Map<String, Value>) -> bool {
    let Some(o) = s.as_object() else {
        return s == &Value::Bool(true);
    };
    if o.contains_key("properties")
        || o.contains_key("additionalProperties")
        || o.contains_key("x-open-union")
    {
        return true;
    }
    match o.get("type") {
        Some(Value::String(t)) if t == "object" => return true,
        Some(Value::Array(ts)) if ts.iter().any(|t| t == "object") => return true,
        _ => {}
    }
    if let Some(r) = o.get("$ref").and_then(Value::as_str)
        && admits_object(common::resolve(defs, r), defs)
    {
        return true;
    }
    ["anyOf", "oneOf", "allOf"].iter().any(|k| {
        o.get(*k)
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|m| admits_object(m, defs)))
    })
}

/// Payloads exactly as a Lua client would encode them.
#[test]
fn lua_style_payloads() {
    let call = ClientCall::parse(
        "initialize",
        Some(json!({
            "protocol": 1,
            "client": {"name": "agentcode.nvim", "version": "0.1.0", "kind": "editor"},
            "capabilities": []
        })),
    )
    .unwrap();
    let ClientCall::Initialize(p) = call else {
        panic!("wrong method")
    };
    assert_eq!(p.capabilities, ClientCapabilities::default());

    let ClientCall::SessionList(p) = ClientCall::parse("session/list", Some(json!([]))).unwrap()
    else {
        panic!("wrong method")
    };
    assert!(!p.include_archived);

    let call = ClientCall::parse(
        "session/subscribe",
        Some(json!({"session_id": "ses_1", "window": []})),
    )
    .unwrap();
    let ClientCall::SessionSubscribe(p) = call else {
        panic!("wrong method")
    };
    assert_eq!(p.window, Some(Default::default()));

    // Every question skipped, and one answer with nothing chosen.
    for answers in [json!([]), json!({"q1": []})] {
        let call = ClientCall::parse(
            "request/respond",
            Some(json!({
                "session_id": "ses_1", "request_id": "req_1",
                "resolution": {"type": "answers", "answers": answers}
            })),
        )
        .unwrap();
        let ClientCall::RequestRespond(p) = call else {
            panic!("wrong method")
        };
        assert!(matches!(p.resolution, Resolution::Answers(_)));
    }

    let call = ClientCall::parse(
        "session/create",
        Some(json!({
            "project_id": "prj_1", "agent_id": "claude", "config": [], "workspace": []
        })),
    )
    .unwrap();
    let ClientCall::SessionCreate(p) = call else {
        panic!("wrong method")
    };
    assert_eq!(p.config, Some(Default::default()));
    assert_eq!(p.workspace, Some(Default::default()));

    // An empty `data` on an event the editor echoes back, for completeness.
    let e: ac_protocol::Event = serde_json::from_value(json!({
        "scope": "session", "ts": common::TS, "type": "session.updated", "data": []
    }))
    .unwrap();
    assert_eq!(e.event_type(), "session.updated");
    let out = serde_json::to_value(&e).unwrap();
    assert_eq!(out["data"], Value::Object(Default::default()));
}
