//! Serde types for the parts of the Codex app-server protocol this driver
//! uses, written from the vendored schema
//! (`schema/codex_app_server_protocol.schemas.json`, Codex CLI
//! [`crate::CODEX_SCHEMA_VERSION`]).
//!
//! Everything here tolerates what a newer Codex may add: unknown fields are
//! ignored (no `deny_unknown_fields`), enums that Codex extends are kept as
//! strings or carry an `Unknown` fallback, and unknown notifications and
//! server requests are parsed as generic [`Incoming`] messages.
//!
//! The framing is JSON-RPC 2.0 without the `jsonrpc` member, one JSON object
//! per line on the child's stdin and stdout.

pub mod client;
pub mod items;
pub mod notify;
pub mod server;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A JSON-RPC request id: Codex accepts and sends numbers and strings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    /// A number.
    Int(i64),
    /// A string.
    Str(String),
}

impl std::fmt::Display for RequestId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Int(n) => write!(f, "{n}"),
            Self::Str(s) => f.write_str(s),
        }
    }
}

/// A JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcErrorObject {
    /// The error code.
    pub code: i64,
    /// The message.
    #[serde(default)]
    pub message: String,
    /// Extra data. Absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// JSON-RPC "invalid request", which Codex uses for most refusals.
pub const INVALID_REQUEST: i64 = -32600;
/// JSON-RPC "method not found".
pub const METHOD_NOT_FOUND: i64 = -32601;
/// JSON-RPC "invalid params".
pub const INVALID_PARAMS: i64 = -32602;

/// One message read from the app-server.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// The answer to one of our requests.
    Response {
        /// Our request's id.
        id: RequestId,
        /// The result, or the error.
        result: Result<Value, RpcErrorObject>,
    },
    /// A request from the server (approvals, questions, ...).
    Request {
        /// The server's id, echoed in our response.
        id: RequestId,
        /// The method.
        method: String,
        /// The params (`null` when absent).
        params: Value,
    },
    /// A notification.
    Notification {
        /// The method.
        method: String,
        /// The params (`null` when absent).
        params: Value,
    },
}

impl Incoming {
    /// Parses one line. `None` for anything that is not a JSON-RPC message
    /// (blank lines, log output, a response without an id).
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let Value::Object(mut obj) = serde_json::from_str::<Value>(line).ok()? else {
            return None;
        };
        let id = obj
            .remove("id")
            .and_then(|v| serde_json::from_value::<RequestId>(v).ok());
        let method = match obj.remove("method") {
            Some(Value::String(m)) => Some(m),
            _ => None,
        };
        let params = obj.remove("params").unwrap_or(Value::Null);
        match (id, method) {
            (Some(id), Some(method)) => Some(Self::Request { id, method, params }),
            (None, Some(method)) => Some(Self::Notification { method, params }),
            (Some(id), None) => {
                let result = match obj.remove("error") {
                    Some(e) => Err(serde_json::from_value(e).unwrap_or(RpcErrorObject {
                        code: -32603,
                        message: "malformed error".into(),
                        data: None,
                    })),
                    None => Ok(obj.remove("result").unwrap_or(Value::Null)),
                };
                Some(Self::Response { id, result })
            }
            (None, None) => None,
        }
    }
}

/// Builds a request line (no `jsonrpc` member).
pub fn request_line(id: &RequestId, method: &str, params: &Value) -> String {
    let mut m = Map::new();
    m.insert("id".into(), serde_json::to_value(id).unwrap_or(Value::Null));
    m.insert("method".into(), Value::String(method.to_owned()));
    if !params.is_null() {
        m.insert("params".into(), params.clone());
    }
    Value::Object(m).to_string()
}

/// Builds a notification line.
pub fn notification_line(method: &str, params: &Value) -> String {
    let mut m = Map::new();
    m.insert("method".into(), Value::String(method.to_owned()));
    if !params.is_null() {
        m.insert("params".into(), params.clone());
    }
    Value::Object(m).to_string()
}

/// Builds a response line to a server request.
pub fn response_line(id: &RequestId, result: Result<&Value, &RpcErrorObject>) -> String {
    let mut m = Map::new();
    m.insert("id".into(), serde_json::to_value(id).unwrap_or(Value::Null));
    match result {
        Ok(v) => m.insert("result".into(), v.clone()),
        Err(e) => m.insert(
            "error".into(),
            serde_json::to_value(e).unwrap_or(Value::Null),
        ),
    };
    Value::Object(m).to_string()
}

/// Deserialises `T` from a value, ignoring unknown fields; `None` when it
/// does not fit.
pub fn from_value<T: serde::de::DeserializeOwned>(v: Value) -> Option<T> {
    serde_json::from_value(v).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_every_message_shape() {
        let r = Incoming::parse(r#"{"id":0,"result":{"a":1}}"#);
        assert_eq!(
            r,
            Some(Incoming::Response {
                id: RequestId::Int(0),
                result: Ok(json!({"a":1}))
            })
        );
        let e = Incoming::parse(r#"{"id":"x","error":{"code":-32600,"message":"no"}}"#);
        assert!(matches!(e, Some(Incoming::Response { result: Err(_), .. })));
        let n = Incoming::parse(r#"{"method":"warning","params":{"message":"m"},"emittedAtMs":1}"#);
        assert!(matches!(n, Some(Incoming::Notification { .. })));
        let q = Incoming::parse(r#"{"id":5,"method":"item/tool/call","params":{}}"#);
        assert!(matches!(q, Some(Incoming::Request { .. })));
        assert_eq!(Incoming::parse("not json"), None);
        assert_eq!(Incoming::parse(""), None);
    }

    #[test]
    fn lines_have_no_jsonrpc_member() {
        let l = request_line(&RequestId::Int(1), "initialize", &json!({}));
        assert!(!l.contains("jsonrpc"));
        assert_eq!(l, r#"{"id":1,"method":"initialize","params":{}}"#);
    }
}
