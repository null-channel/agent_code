//! Checking that every transcript message parses into the `ac-protocol`
//! types: requests into [`ClientCall`], results into their method's result
//! type, errors into [`ErrorObject`], events into [`Event`] with a known
//! payload.

use std::collections::HashMap;

use ac_protocol::events::{EVENT_METHOD, Event, EventPayload};
use ac_protocol::methods::{ClientCall, Method};
use ac_protocol::{ErrorCode, ErrorObject, Message};
use serde_json::Value;

use crate::format::{Direction, Record, Transcript};

fn p<M: Method>(v: Value) -> Result<(), String> {
    serde_json::from_value::<M::Result>(v)
        .map(|_| ())
        .map_err(|e| format!("not a {} result: {e}", M::NAME))
}

/// Parses a method's result into its type.
pub fn parse_result(method: &str, v: Value) -> Result<(), String> {
    use ac_protocol::methods::*;
    match method {
        names::INITIALIZE => p::<Initialize>(v),
        names::PING => p::<Ping>(v),
        names::SERVER_INFO => p::<ServerInfo>(v),
        names::SERVER_SUBSCRIBE => p::<ServerSubscribe>(v),
        names::SERVER_UNSUBSCRIBE => p::<ServerUnsubscribe>(v),
        names::AGENT_LIST => p::<AgentList>(v),
        names::AGENT_PROBE => p::<AgentProbe>(v),
        names::PROJECT_LIST => p::<ProjectList>(v),
        names::PROJECT_ADD => p::<ProjectAdd>(v),
        names::PROJECT_REMOVE => p::<ProjectRemove>(v),
        names::SESSION_LIST => p::<SessionList>(v),
        names::SESSION_CREATE => p::<SessionCreate>(v),
        names::SESSION_GET => p::<SessionGet>(v),
        names::SESSION_UPDATE => p::<SessionUpdate>(v),
        names::SESSION_DELETE => p::<SessionDelete>(v),
        names::SESSION_FORK => p::<SessionFork>(v),
        names::SESSION_SET_CONFIG => p::<SessionSetConfig>(v),
        names::SESSION_SUBSCRIBE => {
            let r: ac_protocol::sync::SessionSubscribeResult =
                serde_json::from_value(v).map_err(|e| e.to_string())?;
            match r {
                ac_protocol::sync::SessionSubscribeResult::Unknown(_) => {
                    Err("a subscribe result of unknown mode".into())
                }
                _ => Ok(()),
            }
        }
        names::SESSION_UNSUBSCRIBE => p::<SessionUnsubscribe>(v),
        names::SESSION_ITEMS => p::<SessionItems>(v),
        names::SESSION_ITEM => p::<SessionItem>(v),
        names::TURN_START => p::<TurnStart>(v),
        names::TURN_STEER => p::<TurnSteer>(v),
        names::TURN_INTERRUPT => p::<TurnInterrupt>(v),
        names::REQUEST_RESPOND => p::<RequestRespond>(v),
        names::WORKSPACE_DIFF => p::<WorkspaceDiff>(v),
        names::WORKSPACE_REVERT => p::<WorkspaceRevert>(v),
        names::FS_LIST => p::<FsList>(v),
        names::FS_READ => p::<FsRead>(v),
        names::FS_SEARCH => p::<FsSearch>(v),
        names::USAGE_SUMMARY => p::<UsageSummary>(v),
        names::USAGE_TURNS => p::<UsageTurns>(v),
        names::TELEMETRY_STATUS => p::<TelemetryStatus>(v),
        names::TELEMETRY_PREVIEW => p::<TelemetryPreview>(v),
        names::TELEMETRY_LOG => p::<TelemetryLog>(v),
        names::TELEMETRY_SET => p::<TelemetrySet>(v),
        names::TELEMETRY_RESET_ID => p::<TelemetryResetId>(v),
        names::AUTH_TOKEN_CREATE => p::<AuthTokenCreate>(v),
        names::AUTH_TOKEN_LIST => p::<AuthTokenList>(v),
        names::AUTH_TOKEN_REVOKE => p::<AuthTokenRevoke>(v),
        names::AUTH_PAIR_START => p::<AuthPairStart>(v),
        names::AUTH_PAIR_REDEEM => p::<AuthPairRedeem>(v),
        other => Err(format!("no result type for `{other}`")),
    }
}

/// Parses every message of a transcript into the protocol types; returns
/// the problems. A request for an unknown method is accepted only when the
/// server answered it with `method_not_found`.
pub fn check_types(t: &Transcript) -> Vec<String> {
    let mut errs = Vec::new();
    let mut pending: HashMap<(String, u32, String), (String, bool)> = HashMap::new();
    for (i, r) in t.records.iter().enumerate() {
        let Record::Message(m) = r else { continue };
        let at = |e: String| format!("{} record {}: {e}", t.header.scenario, i + 2);
        let msg = match Message::from_value(m.message.clone()) {
            Ok(x) => x,
            Err(e) => {
                errs.push(at(format!("not a JSON-RPC message: {e}")));
                continue;
            }
        };
        match (m.dir, msg) {
            (Direction::ToServer, Message::Request(req)) => {
                let known = match ClientCall::parse(&req.method, req.params.clone()) {
                    Ok(_) => true,
                    Err(e) if e.code == ErrorCode::METHOD_NOT_FOUND => false,
                    Err(e) => {
                        errs.push(at(format!("`{}` params: {}", req.method, e.message)));
                        true
                    }
                };
                pending.insert(
                    (m.client.clone(), m.conn, req.id.to_string()),
                    (req.method, known),
                );
            }
            (Direction::ToClient, Message::Notification(n)) if n.method == EVENT_METHOD => {
                match serde_json::from_value::<Event>(n.params.unwrap_or(Value::Null)) {
                    Ok(e) if matches!(e.payload, EventPayload::Unknown(_)) => {
                        errs.push(at(format!("unknown event type `{}`", e.event_type())));
                    }
                    Ok(_) => {}
                    Err(e) => errs.push(at(format!("not an Event: {e}"))),
                }
            }
            (Direction::ToClient, Message::Response(resp)) => {
                let key = resp
                    .id
                    .as_ref()
                    .map(|id| (m.client.clone(), m.conn, id.to_string()));
                let req = key.and_then(|k| pending.remove(&k));
                match (resp.outcome, req) {
                    (Ok(v), Some((method, true))) => {
                        if let Err(e) = parse_result(&method, v) {
                            errs.push(at(e));
                        }
                    }
                    (Ok(_), _) => errs.push(at("a result for an unknown request".into())),
                    (Err(e), Some((method, false))) if e.code != ErrorCode::METHOD_NOT_FOUND => {
                        errs.push(at(format!("unknown method `{method}` got {e:?}")));
                    }
                    (Err(ErrorObject { .. }), _) => {}
                }
            }
            (dir, other) => errs.push(at(format!("unexpected {dir:?} message {other:?}"))),
        }
    }
    errs
}
