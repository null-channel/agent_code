//! The typed driver error.

use std::borrow::Cow;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{ErrorCode, ErrorData, ErrorObject};
use crate::open_enum;

/// Why a driver call failed.
///
/// On the wire (stdio driver protocol, `fatal` events) it is an object
/// `{code, message, capability?}`; an unknown `code` becomes
/// [`DriverError::Other`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DriverError {
    /// The driver lacks the capability (a field name of `Capabilities`, or
    /// `permission_mode` / `config` for a value it does not offer).
    #[error("unsupported: {capability}")]
    Unsupported {
        /// The capability.
        capability: String,
    },
    /// The call's params are invalid.
    #[error("invalid params: {message}")]
    InvalidParams {
        /// What is wrong.
        message: String,
    },
    /// The named session, turn or request does not exist.
    #[error("not found: {message}")]
    NotFound {
        /// What was not found.
        message: String,
    },
    /// Not valid now, for example starting a turn while one runs.
    #[error("invalid state: {message}")]
    InvalidState {
        /// Why.
        message: String,
    },
    /// The harness is not installed.
    #[error("not installed: {message}")]
    NotInstalled {
        /// What is missing and how to install it.
        message: String,
    },
    /// The harness is not signed in.
    #[error("not authenticated: {message}")]
    NotAuthenticated {
        /// How to sign in.
        message: String,
    },
    /// The harness process died or stopped responding.
    #[error("harness crashed: {message}")]
    Crashed {
        /// What happened.
        message: String,
    },
    /// The harness reported an error.
    #[error("agent error: {message}")]
    Agent {
        /// The harness's message.
        message: String,
    },
    /// Anything else, including codes this version does not know.
    #[error("{code}: {message}")]
    Other {
        /// The code as received, or `internal`.
        code: String,
        /// What happened.
        message: String,
    },
}

open_enum! {
    /// Driver error codes.
    pub enum DriverErrorCode {
        /// See `DriverError::Unsupported`; `capability` is set.
        Unsupported = "unsupported",
        /// Invalid params.
        InvalidParams = "invalid_params",
        /// Unknown session, turn or request.
        NotFound = "not_found",
        /// Not valid now.
        InvalidState = "invalid_state",
        /// The harness is not installed.
        NotInstalled = "not_installed",
        /// The harness is not signed in.
        NotAuthenticated = "not_authenticated",
        /// The harness process died.
        Crashed = "crashed",
        /// The harness reported an error.
        Agent = "agent",
        /// Anything else.
        Internal = "internal",
    }
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[schemars(
    rename = "DriverError",
    description = "Why a driver call failed. `capability` is set for `unsupported`."
)]
struct DriverErrorWire {
    /// What kind of failure.
    code: DriverErrorCode,
    /// A human-readable description.
    #[serde(default)]
    message: String,
    /// For `unsupported`: the capability. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capability: Option<String>,
}

impl DriverError {
    /// The error code.
    pub fn code(&self) -> DriverErrorCode {
        match self {
            Self::Unsupported { .. } => DriverErrorCode::Unsupported,
            Self::InvalidParams { .. } => DriverErrorCode::InvalidParams,
            Self::NotFound { .. } => DriverErrorCode::NotFound,
            Self::InvalidState { .. } => DriverErrorCode::InvalidState,
            Self::NotInstalled { .. } => DriverErrorCode::NotInstalled,
            Self::NotAuthenticated { .. } => DriverErrorCode::NotAuthenticated,
            Self::Crashed { .. } => DriverErrorCode::Crashed,
            Self::Agent { .. } => DriverErrorCode::Agent,
            Self::Other { code, .. } => DriverErrorCode::parse(code),
        }
    }

    /// The message (for `Unsupported`, the capability).
    pub fn message(&self) -> &str {
        match self {
            Self::Unsupported { capability } => capability,
            Self::InvalidParams { message }
            | Self::NotFound { message }
            | Self::InvalidState { message }
            | Self::NotInstalled { message }
            | Self::NotAuthenticated { message }
            | Self::Crashed { message }
            | Self::Agent { message }
            | Self::Other { message, .. } => message,
        }
    }

    /// The JSON-RPC error a driver answers with on the stdio protocol, and
    /// the server forwards to a client: `unsupported` (-32005) with
    /// `data.capability`, `invalid_params` (-32602), `not_found` (-32003),
    /// `invalid_state` (-32007), and `driver_error` (-32006) with
    /// `data.detail` for the rest. `data.driver` always holds the typed
    /// error.
    pub fn to_error_object(&self) -> ErrorObject {
        let code = match self {
            Self::Unsupported { .. } => ErrorCode::UNSUPPORTED,
            Self::InvalidParams { .. } => ErrorCode::INVALID_PARAMS,
            Self::NotFound { .. } => ErrorCode::NOT_FOUND,
            Self::InvalidState { .. } => ErrorCode::INVALID_STATE,
            _ => ErrorCode::DRIVER_ERROR,
        };
        let data = ErrorData {
            capability: match self {
                Self::Unsupported { capability } => Some(capability.clone()),
                _ => None,
            },
            detail: (code == ErrorCode::DRIVER_ERROR).then(|| self.message().to_owned()),
            driver: Some(self.clone()),
            ..ErrorData::default()
        };
        ErrorObject::new(code, self.to_string()).with_data(data)
    }

    /// Recovers the typed error from a JSON-RPC error: `data.driver` when
    /// present, otherwise a best effort from the code.
    pub fn from_error_object(e: &ErrorObject) -> Self {
        if let Some(d) = e.data.as_ref().and_then(|d| d.driver.clone()) {
            return d;
        }
        let message = e.message.clone();
        match e.code {
            ErrorCode::UNSUPPORTED => Self::Unsupported {
                capability: e
                    .data
                    .as_ref()
                    .and_then(|d| d.capability.clone())
                    .unwrap_or(message),
            },
            ErrorCode::INVALID_PARAMS => Self::InvalidParams { message },
            ErrorCode::NOT_FOUND => Self::NotFound { message },
            ErrorCode::INVALID_STATE => Self::InvalidState { message },
            _ => Self::Other {
                code: "internal".to_owned(),
                message,
            },
        }
    }

    fn to_wire(&self) -> DriverErrorWire {
        DriverErrorWire {
            code: self.code(),
            message: match self {
                Self::Unsupported { capability } => format!("unsupported: {capability}"),
                other => other.message().to_owned(),
            },
            capability: match self {
                Self::Unsupported { capability } => Some(capability.clone()),
                _ => None,
            },
        }
    }

    fn from_wire(w: DriverErrorWire) -> Self {
        let message = w.message;
        match w.code {
            DriverErrorCode::Unsupported => Self::Unsupported {
                capability: w.capability.unwrap_or(message),
            },
            DriverErrorCode::InvalidParams => Self::InvalidParams { message },
            DriverErrorCode::NotFound => Self::NotFound { message },
            DriverErrorCode::InvalidState => Self::InvalidState { message },
            DriverErrorCode::NotInstalled => Self::NotInstalled { message },
            DriverErrorCode::NotAuthenticated => Self::NotAuthenticated { message },
            DriverErrorCode::Crashed => Self::Crashed { message },
            DriverErrorCode::Agent => Self::Agent { message },
            DriverErrorCode::Internal => Self::Other {
                code: "internal".to_owned(),
                message,
            },
            DriverErrorCode::Unknown(code) => Self::Other { code, message },
        }
    }
}

impl Serialize for DriverError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_wire().serialize(s)
    }
}

impl<'de> Deserialize<'de> for DriverError {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        DriverErrorWire::deserialize(d).map(Self::from_wire)
    }
}

impl JsonSchema for DriverError {
    fn schema_name() -> Cow<'static, str> {
        "DriverError".into()
    }
    fn json_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
        DriverErrorWire::json_schema(g)
    }
}
