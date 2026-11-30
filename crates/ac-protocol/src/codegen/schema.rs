//! The JSON Schema document and the method and event tables.

use schemars::generate::SchemaSettings;
use serde_json::{Value, json};

use crate::bridge::BridgeStatusParams;
use crate::driver::{DRIVER_METHODS, DRIVER_PROTOCOL_VERSION, DriverEvent, DriverEventParams};
use crate::error::{ErrorCode, ErrorObject};
use crate::events::{EVENTS, Event, EventPayload};
use crate::jsonrpc::{RpcNotification, RpcRequest, RpcResponse};
use crate::methods::CLIENT_METHODS;
use crate::model::RequestBody;
use crate::notifications::NOTIFICATIONS;
use crate::{PROTOCOL_VERSION, driver, events, methods};

/// The whole protocol as one JSON Schema document: every wire type under
/// `$defs`, keyed by its Rust type name.
///
/// The schemas describe what a conforming sender writes (`None` omitted).
/// Readers are more lenient than the schema: `null` is accepted wherever a
/// field is optional, an empty array wherever an object is expected, unknown
/// fields are ignored, and open enums and unions accept values not listed.
///
/// Required versus optional: a property is required when the writer always
/// writes it, which is every non-`Option` field. A required property that
/// carries a `default` keyword is still optional for readers (the Rust types
/// default it). The one exception is the top-level params type of every
/// method (client and driver protocol): there a defaulted field is optional,
/// so a caller can omit it (`session/list {}`).
pub fn protocol_schema() -> Value {
    let mut g = SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator();
    methods::register_client_schemas(&mut g);
    events::register_event_schemas(&mut g);
    driver::methods::register_driver_schemas(&mut g);
    g.subschema_for::<Event>();
    g.subschema_for::<EventPayload>();
    g.subschema_for::<RequestBody>();
    g.subschema_for::<DriverEvent>();
    g.subschema_for::<DriverEventParams>();
    g.subschema_for::<BridgeStatusParams>();
    g.subschema_for::<RpcRequest>();
    g.subschema_for::<RpcNotification>();
    g.subschema_for::<RpcResponse>();
    g.subschema_for::<ErrorObject>();
    let mut defs = g.take_definitions(true);
    let params = CLIENT_METHODS
        .iter()
        .map(|m| m.params)
        .chain(DRIVER_METHODS.iter().map(|m| m.params));
    for name in params {
        if let Some(def) = defs.get_mut(name) {
            relax_defaulted(def);
        }
    }
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "agentcode protocol",
        "description": "Every wire type of the agentcode client/server protocol (version 1), the stdio driver protocol and the bridge notification. Generated from crates/ac-protocol; do not edit.",
        "x-protocol-version": PROTOCOL_VERSION,
        "x-driver-protocol-version": DRIVER_PROTOCOL_VERSION,
        "$defs": defs,
    })
}

/// Removes from `required` every property that has a `default`, so callers
/// may omit it.
fn relax_defaulted(def: &mut Value) {
    let defaulted: Vec<String> = def
        .get("properties")
        .and_then(Value::as_object)
        .map(|props| {
            props
                .iter()
                .filter(|(_, p)| p.get("default").is_some())
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    let Some(obj) = def.as_object_mut() else {
        return;
    };
    let Some(Value::Array(required)) = obj.get_mut("required") else {
        return;
    };
    required.retain(|r| r.as_str().is_none_or(|r| !defaulted.iter().any(|d| d == r)));
    if required.is_empty() {
        obj.remove("required");
    }
}

/// `methods.json`: client methods, driver methods, notifications and error
/// codes.
pub fn methods_table() -> Value {
    let codes: Vec<Value> = ErrorCode::ALL
        .iter()
        .map(|(c, n)| json!({ "code": c.0, "name": n }))
        .collect();
    json!({
        "protocol_version": PROTOCOL_VERSION,
        "driver_protocol_version": DRIVER_PROTOCOL_VERSION,
        "client_methods": CLIENT_METHODS,
        "driver_methods": DRIVER_METHODS,
        "notifications": NOTIFICATIONS,
        "error_codes": codes,
    })
}

/// `events.json`: every event type with its scope, durability and data type.
pub fn events_table() -> Value {
    json!({
        "protocol_version": PROTOCOL_VERSION,
        "notification": events::EVENT_METHOD,
        "events": EVENTS,
    })
}
