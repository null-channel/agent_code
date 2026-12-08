//! Identifiers.
//!
//! Every server-issued identifier is an opaque string with a type prefix
//! (`prj_`, `ses_`, `trn_`, `itm_`, `req_`, `tok_`, `srv_`). New identifiers
//! are the prefix followed by a UUIDv7 in lowercase hex without dashes, so
//! they sort by creation time. Parsing checks the prefix and that the rest is
//! non-empty and free of whitespace and control characters; clients must not
//! interpret the part after the prefix.
//!
//! Driver-local identifiers (see [`crate::driver`]) are plain strings and do
//! not use these types.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Why a string is not a valid identifier of the expected kind.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    /// The string does not start with the expected prefix.
    #[error("identifier `{value}` does not start with `{expected}`")]
    WrongPrefix {
        /// The prefix this identifier kind requires, for example `ses_`.
        expected: &'static str,
        /// The rejected value.
        value: String,
    },
    /// Nothing follows the prefix, or it contains whitespace or control
    /// characters.
    #[error("identifier `{value}` has an empty or malformed body")]
    BadBody {
        /// The rejected value.
        value: String,
    },
}

fn valid_body(body: &str) -> bool {
    !body.is_empty() && !body.chars().any(|c| c.is_whitespace() || c.is_control())
}

macro_rules! define_id {
    ($(#[doc = $doc:literal])* $name:ident, $prefix:literal) => {
        $(#[doc = $doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// The prefix every identifier of this kind starts with.
            pub const PREFIX: &'static str = $prefix;

            /// A new identifier: the prefix and a UUIDv7, so identifiers
            /// created later sort after earlier ones.
            pub fn generate() -> Self {
                Self(format!("{}{}", $prefix, uuid::Uuid::now_v7().simple()))
            }

            /// Parses an identifier, checking its prefix.
            pub fn parse(s: &str) -> Result<Self, IdError> {
                let Some(body) = s.strip_prefix($prefix) else {
                    return Err(IdError::WrongPrefix { expected: $prefix, value: s.to_owned() });
                };
                if !valid_body(body) {
                    return Err(IdError::BadBody { value: s.to_owned() });
                }
                Ok(Self(s.to_owned()))
            }

            /// The identifier as a string, prefix included.
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Consumes the identifier, returning the string.
            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = IdError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::parse(s)
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;
            fn try_from(s: String) -> Result<Self, Self::Error> {
                Self::parse(&s)
            }
        }

        impl TryFrom<&str> for $name {
            type Error = IdError;
            fn try_from(s: &str) -> Result<Self, Self::Error> {
                Self::parse(s)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                Self::parse(&s).map_err(serde::de::Error::custom)
            }
        }

        impl schemars::JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                let doc = crate::open::join_doc(&[$($doc),*]);
                schemars::json_schema!({
                    "description": doc,
                    "type": "string",
                    "pattern": concat!("^", $prefix, "\\S+$"),
                    "x-id-prefix": $prefix,
                })
            }
        }
    };
}

define_id!(
    /// Identifies a project (a root directory on the server). Prefix `prj_`.
    ProjectId,
    "prj_"
);
define_id!(
    /// Identifies a session. Prefix `ses_`.
    SessionId,
    "ses_"
);
define_id!(
    /// Identifies a turn within a session. Prefix `trn_`.
    TurnId,
    "trn_"
);
define_id!(
    /// Identifies an item within a turn. Prefix `itm_`.
    ItemId,
    "itm_"
);
define_id!(
    /// Identifies a request (a permission or question waiting on a person).
    /// Prefix `req_`. Not to be confused with a JSON-RPC request id
    /// ([`crate::jsonrpc::RpcId`]).
    RequestId,
    "req_"
);
define_id!(
    /// Identifies an access token (never the secret itself). Prefix `tok_`.
    TokenId,
    "tok_"
);
define_id!(
    /// Identifies a server installation. Prefix `srv_`. Stable across
    /// restarts of the same server.
    ServerId,
    "srv_"
);
define_id!(
    /// Identifies another computer whose server this server relays
    /// (`machine/*`). Prefix `mch_`. Given by the relaying server and
    /// meaningful only to it. This server's own computer has no id: where a
    /// `machine_id` is optional, absent means here.
    MachineId,
    "mch_"
);

/// Identifies an agent: the id a person picks when starting a session, for
/// example `claude`, `codex` or `reviewer` for an agent file `reviewer.md`.
///
/// Unprefixed, chosen by configuration. Never branch on its value; read
/// capabilities instead (AGENTS.md rule 3).
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(transparent)]
pub struct AgentId(pub String);

impl AgentId {
    /// The id as a string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for AgentId {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

/// The kind of driver behind an agent, as written in config
/// (`driver = "..."`): for example `codex`, `claude`, `acp`, `native`, `ext`.
///
/// A plain string on purpose: it is for display, configuration and
/// telemetry counts. Code outside a driver must never branch on it; compare
/// capabilities instead (AGENTS.md rule 3).
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(transparent)]
pub struct DriverKind(pub String);

impl DriverKind {
    /// The kind as a string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DriverKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for DriverKind {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}
