//! Small serde helpers shared by the wire types.
//!
//! Tolerance rules they implement (protocol.md section 5, and the crate
//! docs):
//!
//! - absent and `null` are equivalent;
//! - an empty JSON array is accepted wherever an object is expected, because
//!   Lua's JSON encoders (Neovim's `vim.json.encode`) write an empty table as
//!   `[]` and cannot tell an empty list from an empty object.

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

/// Parses `v` as `T`, reading an empty array as an empty object when `T` is
/// not itself a list. Shared by the helpers below.
fn lenient_value<T: DeserializeOwned>(v: Value) -> Result<T, serde_json::Error> {
    match v {
        Value::Array(a) if a.is_empty() => {
            // An object-typed `T` accepts `{}`; a list-typed `T` accepts `[]`.
            serde_json::from_value(Value::Object(Map::new()))
                .or_else(|_| serde_json::from_value(Value::Array(Vec::new())))
        }
        v => serde_json::from_value(v),
    }
}

/// Deserialises a field that has a default, treating an explicit `null` like
/// an absent field and an empty array like an empty object.
///
/// Use together with `#[serde(default)]`.
pub(crate) fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    match Value::deserialize(d)? {
        Value::Null => Ok(T::default()),
        v => lenient_value(v).map_err(D::Error::custom),
    }
}

/// Deserialises an optional object-typed field: `null` is `None`, and an
/// empty array is read as an empty object.
///
/// Use together with `#[serde(default, skip_serializing_if =
/// "Option::is_none")]`.
pub(crate) fn opt_object<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => lenient_value(v).map(Some).map_err(D::Error::custom),
    }
}

/// Deserialises a required object-typed field, reading an empty array as an
/// empty object.
pub(crate) fn object<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    lenient_value(Value::deserialize(d)?).map_err(D::Error::custom)
}

/// Reads method params: absent, `null` and an empty array are all `{}`.
pub(crate) fn params_value(params: Option<Value>) -> Value {
    match params {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(Value::Array(a)) if a.is_empty() => Value::Object(Map::new()),
        Some(v) => v,
    }
}

/// `skip_serializing_if` helper for `bool` fields whose default is `false`.
pub(crate) fn is_false(b: &bool) -> bool {
    !*b
}
