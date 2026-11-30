//! Round trips for every wire type, and agreement between the schema's
//! required sets and what serde accepts.
//!
//! The JSON Schema drives this: for every definition (and for every member
//! of every top-level union) the tests build sample instances, once with
//! every property present and once with only the properties readers require
//! (every optional and defaulted property absent). Each is parsed into the
//! Rust type, written back and parsed again. The typed values must be equal,
//! the written JSON must satisfy the schema (required properties present, no
//! optional property written as `null`), and a full sample must be written
//! back unchanged.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeSet;

use ac_protocol::events::{EVENTS, EventPayload};
use ac_protocol::model::{ContentBlock, ItemBody, RequestBody, ToolContent};
use common::Fill;
use serde_json::Value;

/// Types whose JSON is normalised on write, so a full sample is not written
/// back byte for byte: `RpcResponse` (a sample has both `result` and
/// `error`; only the error is kept) and `DriverError` (an `unsupported` error
/// rewrites `message`), plus the types that contain them.
const NORMALISING: &[&str] = &[
    "RpcResponse",
    "DriverError",
    "ErrorData",
    "ErrorObject",
    "FatalEvent",
    "DriverEvent",
    "DriverEventParams",
];

/// Types a minimal sample cannot satisfy because of a rule the schema does not
/// express: a response needs exactly one of `result` and `error`, both
/// optional properties.
const MIN_EXEMPT: &[&str] = &["RpcResponse"];

fn round_trip_all(fill: Fill) -> usize {
    let defs = common::defs();
    let registry = common::registry();
    let schema_names: BTreeSet<&str> = defs.keys().map(String::as_str).collect();
    let registry_names: BTreeSet<&str> = registry.keys().copied().collect();
    assert_eq!(
        schema_names, registry_names,
        "the test registry must list exactly the schema definitions"
    );

    let mut failures = Vec::new();
    let mut checked = 0;
    for (name, schema) in &defs {
        if fill == Fill::Min && MIN_EXEMPT.contains(&name.as_str()) {
            continue;
        }
        let rt = registry[name.as_str()];
        for (inst, _) in common::instances_with(schema, &defs, fill) {
            checked += 1;
            match rt(&inst) {
                Err(e) => failures.push(format!("{name}: {e}\n  input: {inst}")),
                Ok((_, false)) => failures.push(format!("{name}: typed values differ")),
                Ok((out, true)) => {
                    if fill == Fill::Full && out != inst && !NORMALISING.contains(&name.as_str()) {
                        failures.push(format!("{name}: JSON changed\n  in:  {inst}\n  out: {out}"));
                    }
                    for e in common::validate_written(&out, schema, &defs) {
                        failures.push(format!("{name}: written JSON: {e}\n  out: {out}"));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    checked
}

#[test]
fn every_definition_round_trips_with_every_property() {
    let checked = round_trip_all(Fill::Full);
    assert!(checked > 300, "only {checked} instances checked");
}

#[test]
fn every_definition_round_trips_with_only_required_properties() {
    let checked = round_trip_all(Fill::Min);
    assert!(checked > 300, "only {checked} instances checked");
}

/// For every type: removing a property the schema lets readers omit (not
/// required, or required with a `default`) must still parse, and removing
/// one it requires must fail.
#[test]
fn schema_required_sets_match_serde() {
    let defs = common::defs();
    let registry = common::registry();
    let mut failures = Vec::new();
    let mut required_checked = 0;
    let mut optional_checked = 0;
    for (name, schema) in &defs {
        let rt = registry[name.as_str()];
        for (inst, parts) in common::instances_with(schema, &defs, Fill::Full) {
            let Some(map) = inst.as_object() else {
                continue;
            };
            let props = common::properties_of(&parts, &defs);
            // The content key of an adjacently tagged variant (`data`) is
            // written always but parses as `{}` when absent, so its removal
            // succeeds exactly when the body accepts `{}`.
            let content_key = parts.iter().skip(1).find_map(|p| {
                p.get("properties")?
                    .as_object()?
                    .keys()
                    .find(|k| k.as_str() == "data")
                    .cloned()
            });
            for key in map.keys() {
                if Some(key) == content_key.as_ref() {
                    continue;
                }
                let Some((_, optional)) = props.get(key) else {
                    failures.push(format!("{name}: sample has `{key}`, not in the schema"));
                    continue;
                };
                let mut v = inst.clone();
                v.as_object_mut().unwrap().remove(key);
                let parsed = rt(&v).is_ok();
                if *optional {
                    optional_checked += 1;
                } else {
                    required_checked += 1;
                }
                if *optional && !parsed {
                    failures.push(format!(
                        "{name}: `{key}` is optional in the schema but serde requires it"
                    ));
                }
                if !*optional && parsed {
                    failures.push(format!(
                        "{name}: `{key}` is required in the schema but serde accepts it absent"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(
        required_checked > 300 && optional_checked > 300,
        "only {required_checked} required and {optional_checked} optional properties checked"
    );
}

/// Every union variant the brief names is covered by a schema instance.
#[test]
fn every_variant_is_sampled() {
    let defs = common::defs();
    let tags = |def: &str, key: &str| -> BTreeSet<String> {
        common::instances(&defs[def], &defs)
            .iter()
            .filter_map(|i| i.get(key).and_then(Value::as_str).map(str::to_owned))
            .collect()
    };
    let known = |k: &[&str]| -> BTreeSet<String> { k.iter().map(|s| (*s).to_owned()).collect() };
    assert_eq!(tags("ItemBody", "kind"), known(ItemBody::KNOWN));
    assert_eq!(tags("Item", "kind"), known(ItemBody::KNOWN));
    assert_eq!(tags("ContentBlock", "type"), known(ContentBlock::KNOWN));
    assert_eq!(tags("ToolContent", "type"), known(ToolContent::KNOWN));
    assert_eq!(tags("RequestBody", "kind"), known(RequestBody::KNOWN));
    assert_eq!(tags("Request", "kind"), known(RequestBody::KNOWN));
    assert_eq!(tags("Event", "type"), known(EventPayload::KNOWN));
    assert_eq!(EventPayload::KNOWN.len(), EVENTS.len());
    assert_eq!(
        tags("Resolution", "type"),
        known(&["option", "answers", "declined"])
    );
    assert_eq!(tags("Workspace", "mode"), known(&["in_place", "worktree"]));
    assert_eq!(
        tags("McpServer", "transport"),
        known(&["stdio", "http", "sse"])
    );
    assert_eq!(
        tags("SessionSubscribeResult", "mode"),
        known(&["replay", "snapshot"])
    );
    assert_eq!(tags("DriverEvent", "type").len(), 13);
}

/// The validator used above catches the mistakes it claims to.
#[test]
fn validator_catches_writer_mistakes() {
    let defs = common::defs();
    let turn = serde_json::json!({
        "id": "trn_1", "session_id": "ses_1", "index": 0, "status": "running",
        "started_at": common::TS, "usage": {}
    });
    assert!(common::validate_written(&turn, &defs["Turn"], &defs).is_empty());
    let mut null_optional = turn.clone();
    null_optional["model"] = Value::Null;
    assert!(!common::validate_written(&null_optional, &defs["Turn"], &defs).is_empty());
    let mut missing = turn.clone();
    missing.as_object_mut().unwrap().remove("usage");
    assert!(!common::validate_written(&missing, &defs["Turn"], &defs).is_empty());
    let bad_body = serde_json::json!({"type": "option", "note": "x"});
    assert!(!common::validate_written(&bad_body, &defs["Resolution"], &defs).is_empty());
    let unknown = serde_json::json!({"type": "shrug", "anything": 1});
    assert!(common::validate_written(&unknown, &defs["Resolution"], &defs).is_empty());
}
