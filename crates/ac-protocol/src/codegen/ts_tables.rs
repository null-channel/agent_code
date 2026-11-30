//! TypeScript maps and data tables: `methods.ts`, `events.ts`,
//! `constants.ts`.

use serde_json::{Map, Value};

use super::{HEADER, canonical};
use crate::PROTOCOL_VERSION;
use crate::driver::{DRIVER_METHODS, DRIVER_PROTOCOL_VERSION};
use crate::error::ErrorCode;
use crate::events::{EVENT_METHOD, EVENTS};
use crate::framing::MAX_MESSAGE_BYTES;
use crate::methods::CLIENT_METHODS;
use crate::notifications::NOTIFICATIONS;

fn q(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// A JSON value as a TypeScript literal (JSON is valid TypeScript), with
/// sorted keys and two-space indentation.
fn ts_literal(v: &Value) -> String {
    serde_json::to_string_pretty(&canonical(v)).unwrap_or_default()
}

fn table_literal<T: serde::Serialize>(rows: &[T]) -> String {
    ts_literal(&serde_json::to_value(rows).unwrap_or(Value::Null))
}

/// Renders `methods.ts`.
pub(super) fn methods_file() -> String {
    let mut out = String::from(HEADER);
    out.push_str("import type * as T from \"./types.js\";\n\n");

    out.push_str("/** Client-to-server methods: name to params and result. */\n");
    out.push_str("export interface ClientMethods {\n");
    for m in CLIENT_METHODS {
        out.push_str(&format!(
            "  {}: {{ params: T.{}; result: T.{} }};\n",
            q(m.name),
            m.params,
            m.result
        ));
    }
    out.push_str("}\n\n");
    out.push_str(
        "/** A client method name. */\nexport type ClientMethodName = keyof ClientMethods;\n\n",
    );
    out.push_str("/** The params of client method `M`. */\nexport type ClientParams<M extends ClientMethodName> = ClientMethods[M][\"params\"];\n\n");
    out.push_str("/** The result of client method `M`. */\nexport type ClientResult<M extends ClientMethodName> = ClientMethods[M][\"result\"];\n\n");

    out.push_str(
        "/** Stdio driver protocol, host-to-driver methods: name to params and result. */\n",
    );
    out.push_str("export interface DriverMethods {\n");
    for m in DRIVER_METHODS {
        out.push_str(&format!(
            "  {}: {{ params: T.{}; result: T.{} }};\n",
            q(m.name),
            m.params,
            m.result
        ));
    }
    out.push_str("}\n\n");
    out.push_str(
        "/** A driver method name. */\nexport type DriverMethodName = keyof DriverMethods;\n\n",
    );

    out.push_str("/** Every notification method: name to params. */\n");
    out.push_str("export interface Notifications {\n");
    for n in NOTIFICATIONS {
        out.push_str(&format!("  {}: T.{};\n", q(n.name), n.params));
    }
    out.push_str("}\n\n");

    out.push_str("/** The client method table: scope, mutating flag, whether allowed before `initialize`. */\n");
    out.push_str(&format!(
        "export const CLIENT_METHODS = {} as const;\n\n",
        table_literal(CLIENT_METHODS)
    ));
    out.push_str("/** The stdio driver protocol's method table. */\n");
    out.push_str(&format!(
        "export const DRIVER_METHODS = {} as const;\n\n",
        table_literal(DRIVER_METHODS)
    ));
    out.push_str("/** Every notification method and who sends it. */\n");
    out.push_str(&format!(
        "export const NOTIFICATIONS = {} as const;\n",
        table_literal(NOTIFICATIONS)
    ));
    out
}

/// Renders `events.ts`.
pub(super) fn events_file() -> String {
    let mut out = String::from(HEADER);
    out.push_str("import type * as T from \"./types.js\";\n\n");
    for (scope, name, what) in [
        ("session", "SessionEvents", "Session scope events"),
        ("server", "ServerEvents", "Server scope events"),
    ] {
        out.push_str(&format!("/** {what}: event type to its `data`. */\n"));
        out.push_str(&format!("export interface {name} {{\n"));
        for e in EVENTS.iter().filter(|e| e.scope == scope) {
            out.push_str(&format!("  {}: T.{};\n", q(e.name), e.data));
        }
        out.push_str("}\n\n");
    }
    out.push_str("/** Every known event type. */\nexport type EventType = keyof SessionEvents | keyof ServerEvents;\n\n");
    out.push_str(&format!(
        "/** The notification method that carries events. */\nexport const EVENT_METHOD = {};\n\n",
        q(EVENT_METHOD)
    ));
    out.push_str("/** The event table: scope, durability and data type of every event type. */\n");
    out.push_str(&format!(
        "export const EVENTS = {} as const;\n",
        table_literal(EVENTS)
    ));
    out
}

/// Every open union in the schema: definition name, tag key and the known
/// tag values in declaration order.
fn open_unions(defs: &Map<String, Value>) -> Vec<(String, String, Vec<String>)> {
    let mut out = Vec::new();
    for (name, def) in defs {
        let Some(tag) = def.get("x-open-union").and_then(Value::as_str) else {
            continue;
        };
        let members = def
            .get("anyOf")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let known = members
            .iter()
            .filter_map(|m| {
                // Adjacently tagged: the tag is a property of the member;
                // internally tagged: of the first `allOf` part.
                let props = m
                    .get("properties")
                    .or_else(|| m.get("allOf")?.get(0)?.get("properties"))?;
                props.get(tag)?.get("const")?.as_str().map(str::to_owned)
            })
            .collect();
        out.push((name.clone(), tag.to_owned(), known));
    }
    out.sort();
    out
}

/// Renders `constants.ts`.
pub(super) fn constants_file(defs: &Map<String, Value>) -> String {
    let mut out = String::from(HEADER);
    out.push_str(&format!(
        "\n/** The client/server protocol version. */\nexport const PROTOCOL_VERSION = {PROTOCOL_VERSION};\n"
    ));
    out.push_str(&format!(
        "\n/** The stdio driver protocol version. */\nexport const DRIVER_PROTOCOL_VERSION = {DRIVER_PROTOCOL_VERSION};\n"
    ));
    out.push_str(&format!(
        "\n/**\n * The largest message in bytes (excluding a line terminator) on any transport. The server\n * never sends a larger one: it returns fewer turns, leaves out image data (fetch the item with\n * `session/item`) or sends a snapshot instead of a replay. Clients must not send larger ones.\n */\nexport const MAX_MESSAGE_BYTES = {MAX_MESSAGE_BYTES};\n"
    ));
    out.push_str("\n/** JSON-RPC error codes: standard plus protocol.md section 10. */\nexport const ERROR_CODES = {\n");
    for (code, name) in ErrorCode::ALL {
        out.push_str(&format!("  {name}: {},\n", code.0));
    }
    out.push_str("} as const;\n");
    out.push_str(
        "\n/** An error code name. */\nexport type ErrorCodeName = keyof typeof ERROR_CODES;\n",
    );
    out.push_str("\n/**\n * Every open union: its tag key and the tags this version knows. Values with\n * another tag are unknown variants; see the type guards in `helpers.ts`.\n */\nexport const OPEN_UNIONS = {\n");
    for (name, tag, known) in open_unions(defs) {
        let values: Vec<String> = known.iter().map(|k| q(k)).collect();
        out.push_str(&format!(
            "  {name}: {{ tag: {}, known: [{}] }},\n",
            q(&tag),
            values.join(", ")
        ));
    }
    out.push_str("} as const;\n");
    out.push_str("\n/** The name of an open union in `OPEN_UNIONS`. */\nexport type OpenUnionName = keyof typeof OPEN_UNIONS;\n");
    out
}
