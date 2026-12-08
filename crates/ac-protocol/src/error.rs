//! JSON-RPC error objects, codes and the typed error data.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::driver::DriverError;
use crate::model::Scope;

/// A JSON-RPC error code: the standard codes plus the application codes in
/// protocol.md section 10.
///
/// A plain integer on the wire. Unknown codes are kept as they are.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct ErrorCode(pub i64);

impl ErrorCode {
    /// Invalid JSON was received.
    pub const PARSE_ERROR: Self = Self(-32700);
    /// The JSON is not a valid request object.
    pub const INVALID_REQUEST: Self = Self(-32600);
    /// The method does not exist.
    pub const METHOD_NOT_FOUND: Self = Self(-32601);
    /// Invalid method parameters.
    pub const INVALID_PARAMS: Self = Self(-32602);
    /// Internal error.
    pub const INTERNAL_ERROR: Self = Self(-32603);
    /// Missing or bad token, or the first message was not `initialize`.
    pub const UNAUTHENTICATED: Self = Self(-32001);
    /// The token lacks the scope the method needs. `data.required_scope`
    /// names it. Only for scopes: a path escaping its root is
    /// `invalid_params`.
    pub const FORBIDDEN: Self = Self(-32002);
    /// Unknown id. `data.id` names it.
    pub const NOT_FOUND: Self = Self(-32003);
    /// Conflicts with current state, for example a turn is already running.
    pub const CONFLICT: Self = Self(-32004);
    /// The session's driver lacks the capability. `data.capability` names it.
    pub const UNSUPPORTED: Self = Self(-32005);
    /// The agent failed. `data.detail` carries its message.
    pub const DRIVER_ERROR: Self = Self(-32006);
    /// The operation is not valid in the current state, for example
    /// responding to a resolved request.
    pub const INVALID_STATE: Self = Self(-32007);
    /// What the call is for is on a machine this server relays, and that
    /// machine is not connected. `data.machine_id` names it. The call can
    /// work later: `machine.changed` says when the machine is back.
    pub const UNAVAILABLE: Self = Self(-32008);

    /// Every code this version defines, with its name.
    pub const ALL: &'static [(Self, &'static str)] = &[
        (Self::PARSE_ERROR, "parse_error"),
        (Self::INVALID_REQUEST, "invalid_request"),
        (Self::METHOD_NOT_FOUND, "method_not_found"),
        (Self::INVALID_PARAMS, "invalid_params"),
        (Self::INTERNAL_ERROR, "internal_error"),
        (Self::UNAUTHENTICATED, "unauthenticated"),
        (Self::FORBIDDEN, "forbidden"),
        (Self::NOT_FOUND, "not_found"),
        (Self::CONFLICT, "conflict"),
        (Self::UNSUPPORTED, "unsupported"),
        (Self::DRIVER_ERROR, "driver_error"),
        (Self::INVALID_STATE, "invalid_state"),
        (Self::UNAVAILABLE, "unavailable"),
    ];

    /// The snake_case name of a code this version defines, or `None`.
    pub fn name(self) -> Option<&'static str> {
        Self::ALL.iter().find(|(c, _)| *c == self).map(|(_, n)| *n)
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(n) => write!(f, "{} ({n})", self.0),
            None => write!(f, "{}", self.0),
        }
    }
}

/// The JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, thiserror::Error)]
#[error("{code}: {message}")]
pub struct ErrorObject {
    /// The error code.
    pub code: ErrorCode,
    /// A short human-readable description. Clients may show it; they decide
    /// behaviour from `code` and `data`, never from this text.
    pub message: String,
    /// Structured detail. Absent when there is none. Data that does not fit
    /// the typed shape (from a non-conforming peer) does not fail the error:
    /// it is kept in `ErrorData::raw` and written back unchanged. (Boxed to
    /// keep `Result<_, ErrorObject>` small.)
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tolerant_data",
        serialize_with = "write_data"
    )]
    pub data: Option<Box<ErrorData>>,
}

/// Reads `data`: the typed shape when it fits, otherwise the raw JSON.
fn tolerant_data<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Box<ErrorData>>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        v => Some(Box::new(
            serde_json::from_value::<ErrorData>(v.clone()).unwrap_or_else(|_| ErrorData {
                raw: Some(v),
                ..ErrorData::default()
            }),
        )),
    })
}

/// Writes `data`: the raw JSON when it was kept, otherwise the typed shape.
fn write_data<S: Serializer>(data: &Option<Box<ErrorData>>, s: S) -> Result<S::Ok, S::Error> {
    match data.as_deref() {
        Some(ErrorData { raw: Some(raw), .. }) => raw.serialize(s),
        other => other.serialize(s),
    }
}

/// Structured detail attached to an error. Every member is optional; which
/// ones are set depends on the code.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorData {
    /// For `unsupported` (-32005): the capability the driver lacks, named as
    /// the field of `Capabilities` (`steer`, `fork`, `rewind`, `images`,
    /// `questions`, ...) or `permission_mode` / `config` for a value the
    /// driver does not offer. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<String>,
    /// For `driver_error` (-32006): the agent's own error message. May also
    /// carry extra human-readable detail for other codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// For `forbidden` (-32002): the scope the method needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_scope: Option<Scope>,
    /// For `not_found` (-32003): the identifier that was not found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// For `unavailable` (-32008): the machine that is not connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// For `invalid_params` (-32602): the parameter at fault, as a dotted
    /// path, when known (for example `path` for an `fs/*` path that escapes
    /// its root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// The driver's typed error, when a driver error is the cause: set on the
    /// stdio driver protocol, and forwarded to clients by the server with the
    /// error it caused. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<DriverError>,
    /// The received `data` exactly as it was, when it did not fit this shape
    /// (every typed member is then absent). Never written by this crate's
    /// constructors; not part of the wire shape.
    #[serde(skip)]
    pub raw: Option<Value>,
}

impl ErrorObject {
    /// An error with a code and message and no data.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// Attaches data.
    pub fn with_data(mut self, data: ErrorData) -> Self {
        self.data = Some(Box::new(data));
        self
    }

    /// `-32601`: the method does not exist.
    pub fn method_not_found(method: &str) -> Self {
        Self::new(
            ErrorCode::METHOD_NOT_FOUND,
            format!("unknown method `{method}`"),
        )
    }

    /// `-32602`: the params do not match the method.
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::INVALID_PARAMS, message)
    }

    /// `-32602` naming the param at fault in `data.field` (a dotted path),
    /// for example `path` for an `fs/*` path that escapes its root.
    pub fn invalid_param(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::INVALID_PARAMS, message).with_data(ErrorData {
            field: Some(field.into()),
            ..ErrorData::default()
        })
    }

    /// `-32001`: unauthenticated.
    pub fn unauthenticated(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::UNAUTHENTICATED, message)
    }

    /// `-32002`: the token lacks `scope`.
    pub fn forbidden(scope: Scope) -> Self {
        Self::new(
            ErrorCode::FORBIDDEN,
            format!("this needs the `{scope}` scope"),
        )
        .with_data(ErrorData {
            required_scope: Some(scope),
            ..ErrorData::default()
        })
    }

    /// `-32003`: `id` is unknown.
    pub fn not_found(id: impl Into<String>) -> Self {
        let id = id.into();
        Self::new(ErrorCode::NOT_FOUND, format!("`{id}` not found")).with_data(ErrorData {
            id: Some(id),
            ..ErrorData::default()
        })
    }

    /// `-32004`: conflict.
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::CONFLICT, message)
    }

    /// `-32005`: the driver lacks `capability`.
    pub fn unsupported(capability: impl Into<String>) -> Self {
        let capability = capability.into();
        Self::new(
            ErrorCode::UNSUPPORTED,
            format!("the agent does not support `{capability}`"),
        )
        .with_data(ErrorData {
            capability: Some(capability),
            ..ErrorData::default()
        })
    }

    /// `-32006`: the agent failed with `detail`.
    pub fn driver_error(detail: impl Into<String>) -> Self {
        let detail = detail.into();
        Self::new(ErrorCode::DRIVER_ERROR, "the agent failed").with_data(ErrorData {
            detail: Some(detail),
            ..ErrorData::default()
        })
    }

    /// `-32007`: invalid state.
    pub fn invalid_state(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::INVALID_STATE, message)
    }

    /// `-32008`: the machine `machine_id` is not connected.
    pub fn unavailable(machine_id: impl Into<String>) -> Self {
        let id = machine_id.into();
        Self::new(
            ErrorCode::UNAVAILABLE,
            format!("the machine `{id}` is not connected"),
        )
        .with_data(ErrorData {
            machine_id: Some(id),
            ..ErrorData::default()
        })
    }

    /// `-32603`: internal error.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::INTERNAL_ERROR, message)
    }
}
