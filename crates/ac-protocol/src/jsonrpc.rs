//! The JSON-RPC 2.0 envelope.
//!
//! [`Message`] parses any incoming JSON object and says whether it is a
//! request, a notification or a response. Params and results stay as
//! [`serde_json::Value`] here; [`crate::methods::Method`] gives them types.

use std::fmt;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::error::{ErrorCode, ErrorObject};

/// The JSON-RPC version marker. Serialises as `"2.0"` and rejects anything
/// else.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Version;

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str("2.0")
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        if s == "2.0" {
            Ok(Version)
        } else {
            Err(serde::de::Error::custom(format!(
                "unsupported jsonrpc version `{s}`"
            )))
        }
    }
}

impl JsonSchema for Version {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "JsonRpcVersion".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "Always the string `2.0`.",
            "type": "string",
            "const": "2.0",
        })
    }
}

/// A JSON-RPC request id: a string or an integer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum RpcId {
    /// An integer id.
    Number(i64),
    /// A string id.
    String(String),
}

impl fmt::Display for RpcId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::String(s) => f.write_str(s),
        }
    }
}

impl From<i64> for RpcId {
    fn from(n: i64) -> Self {
        Self::Number(n)
    }
}

impl From<&str> for RpcId {
    fn from(s: &str) -> Self {
        Self::String(s.to_owned())
    }
}

/// A request: a call that expects a response with the same id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RpcRequest {
    /// Always `"2.0"`.
    pub jsonrpc: Version,
    /// Chosen by the caller; echoed in the response.
    pub id: RpcId,
    /// The method name, for example `session/create`.
    pub method: String,
    /// The method's params. Absent is equivalent to `{}` for methods whose
    /// params have no required fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// A notification: a call that gets no response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RpcNotification {
    /// Always `"2.0"`.
    pub jsonrpc: Version,
    /// The method name, for example `event`.
    pub method: String,
    /// The params. Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// A response to a request: exactly one of `result` and `error`.
///
/// `id` is always written; it is `null` only when the request's id could not
/// be read (a parse error), as JSON-RPC 2.0 requires.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcResponse {
    /// The id of the request this answers; `None` for an unreadable request.
    pub id: Option<RpcId>,
    /// The result or the error.
    pub outcome: Result<Value, ErrorObject>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[schemars(
    rename = "RpcResponse",
    description = "A response to a request: exactly one of `result` and `error`."
)]
struct RpcResponseWire {
    /// Always `"2.0"`.
    jsonrpc: Version,
    /// The id of the request this answers. `null` only when the request's id
    /// could not be read.
    id: Option<RpcId>,
    /// The method's result. Present on success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    /// The error. Present on failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<ErrorObject>,
}

impl Serialize for RpcResponse {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let (result, error) = match &self.outcome {
            // A `null` result is still written: `Some(Null)` is not skipped.
            Ok(v) => (Some(v.clone()), None),
            Err(e) => (None, Some(e.clone())),
        };
        let wire = RpcResponseWire {
            jsonrpc: Version,
            id: self.id.clone(),
            result,
            error,
        };
        wire.serialize(s)
    }
}

impl<'de> Deserialize<'de> for RpcResponse {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(d)?;
        if !map.contains_key("id") {
            // JSON-RPC 2.0 requires `id` in every response (`null` when the
            // request's id could not be read).
            return Err(serde::de::Error::custom("response has no `id`"));
        }
        let has_result = map.contains_key("result");
        let wire: RpcResponseWire =
            serde_json::from_value(Value::Object(map)).map_err(serde::de::Error::custom)?;
        let outcome = match (wire.error, has_result) {
            (Some(e), _) => Err(e),
            (None, true) => Ok(wire.result.unwrap_or(Value::Null)),
            (None, false) => {
                return Err(serde::de::Error::custom(
                    "response has neither `result` nor `error`",
                ));
            }
        };
        Ok(RpcResponse {
            id: wire.id,
            outcome,
        })
    }
}

impl JsonSchema for RpcResponse {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "RpcResponse".into()
    }
    fn json_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
        RpcResponseWire::json_schema(g)
    }
}

impl RpcResponse {
    /// A successful response.
    pub fn success(id: RpcId, result: Value) -> Self {
        Self {
            id: Some(id),
            outcome: Ok(result),
        }
    }

    /// A successful response with a typed result.
    pub fn typed_success<T: Serialize>(id: RpcId, result: &T) -> Result<Self, serde_json::Error> {
        Ok(Self::success(id, serde_json::to_value(result)?))
    }

    /// An error response.
    pub fn error(id: Option<RpcId>, error: ErrorObject) -> Self {
        Self {
            id,
            outcome: Err(error),
        }
    }

    /// Converts the outcome to `T` or returns the error object. A result that
    /// does not match `T` becomes an `internal_error`.
    pub fn into_typed<T: DeserializeOwned>(self) -> Result<T, ErrorObject> {
        let v = self.outcome?;
        serde_json::from_value(v)
            .map_err(|e| ErrorObject::new(ErrorCode::INTERNAL_ERROR, format!("bad result: {e}")))
    }
}

/// Why a JSON value is not a JSON-RPC message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MessageError {
    /// The value is not a JSON object.
    #[error("a JSON-RPC message must be an object")]
    NotAnObject,
    /// The object has neither `method` nor `result`/`error`.
    #[error("object is neither a request, a notification nor a response")]
    Unrecognised,
    /// The object has the right shape but a member is invalid.
    #[error("invalid JSON-RPC message: {0}")]
    Invalid(String),
}

impl MessageError {
    /// The JSON-RPC error a receiver should answer with.
    pub fn to_error_object(&self) -> ErrorObject {
        ErrorObject::new(ErrorCode::INVALID_REQUEST, self.to_string())
    }
}

/// Any JSON-RPC message.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// Has `method` and `id`.
    Request(RpcRequest),
    /// Has `method` and no `id`.
    Notification(RpcNotification),
    /// Has `result` or `error`.
    Response(RpcResponse),
}

impl Message {
    /// Classifies and parses a JSON value.
    pub fn from_value(value: Value) -> Result<Self, MessageError> {
        let Value::Object(map) = value else {
            return Err(MessageError::NotAnObject);
        };
        let invalid = |e: serde_json::Error| MessageError::Invalid(e.to_string());
        if map.contains_key("method") {
            if map.get("id").is_some_and(|id| !id.is_null()) {
                serde_json::from_value(Value::Object(map))
                    .map(Message::Request)
                    .map_err(invalid)
            } else {
                serde_json::from_value(Value::Object(map))
                    .map(Message::Notification)
                    .map_err(invalid)
            }
        } else if map.contains_key("result") || map.contains_key("error") {
            serde_json::from_value(Value::Object(map))
                .map(Message::Response)
                .map_err(invalid)
        } else {
            Err(MessageError::Unrecognised)
        }
    }

    /// Serialises to a JSON value.
    pub fn to_value(&self) -> Value {
        // Serialising these types cannot fail: every key is a string and no
        // custom serialiser returns an error for them.
        let r = match self {
            Message::Request(r) => serde_json::to_value(r),
            Message::Notification(n) => serde_json::to_value(n),
            Message::Response(r) => serde_json::to_value(r),
        };
        r.unwrap_or(Value::Null)
    }

    /// The method name of a request or notification.
    pub fn method(&self) -> Option<&str> {
        match self {
            Message::Request(r) => Some(&r.method),
            Message::Notification(n) => Some(&n.method),
            Message::Response(_) => None,
        }
    }
}

impl Serialize for Message {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Message::Request(r) => r.serialize(s),
            Message::Notification(n) => n.serialize(s),
            Message::Response(r) => r.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for Message {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        Message::from_value(v).map_err(serde::de::Error::custom)
    }
}

impl From<RpcRequest> for Message {
    fn from(r: RpcRequest) -> Self {
        Message::Request(r)
    }
}

impl From<RpcNotification> for Message {
    fn from(n: RpcNotification) -> Self {
        Message::Notification(n)
    }
}

impl From<RpcResponse> for Message {
    fn from(r: RpcResponse) -> Self {
        Message::Response(r)
    }
}

/// Deserialises params into `T`, treating absent, `null` and empty-array
/// params as `{}` (an empty Lua table encodes as `[]`). Positional params are
/// not supported: any other array is `invalid_params`.
pub fn parse_params<T: DeserializeOwned>(params: Option<Value>) -> Result<T, ErrorObject> {
    serde_json::from_value(crate::util::params_value(params))
        .map_err(|e| ErrorObject::invalid_params(e.to_string()))
}

impl RpcRequest {
    /// A request with untyped params.
    pub fn new(id: RpcId, method: impl Into<String>, params: Option<Value>) -> Self {
        Self {
            jsonrpc: Version,
            id,
            method: method.into(),
            params,
        }
    }
}

impl RpcNotification {
    /// A notification with untyped params.
    pub fn new(method: impl Into<String>, params: Option<Value>) -> Self {
        Self {
            jsonrpc: Version,
            method: method.into(),
            params,
        }
    }
}
