//! Open enums and open tagged unions.
//!
//! Protocol version 1 may gain enum values and union variants without a
//! version bump (protocol.md section 4). A reader that meets a value it does
//! not know must keep going, so every open type here has an explicit
//! `Unknown` variant that keeps the raw data:
//!
//! - [`open_enum!`](crate::open_enum) declares a string enum. An unknown
//!   string deserialises to `Unknown(String)` and serialises back unchanged.
//! - [`open_union!`](crate::open_union) declares a tagged union whose variants
//!   each wrap a struct. An unknown tag deserialises to
//!   `Unknown(UnknownVariant)`, which keeps the tag and the other fields, and
//!   serialises back unchanged. A *known* tag with malformed fields is still
//!   an error: tolerance is for growth, not for corruption.
//!
//! JSON Schema representation (read by the TypeScript generator in
//! [`crate::codegen`]):
//!
//! - open enum: `{"x-open-enum": true, "anyOf": [{"type": "string", "enum":
//!   [...]}, {"type": "string"}]}`. TypeScript: `"a" | "b" | (string & {})`,
//!   which admits any string and keeps autocomplete for the known ones.
//! - open union: `{"x-open-union": "<tag>", "anyOf": [<variants>..., <fallback>]}`
//!   where the fallback carries `"x-unknown-variant": true`. TypeScript drops
//!   the fallback so the union stays discriminated; readers must still have a
//!   `default` branch (`packages/protocol` has type guards for that).
//!
//! Every enum and tagged union that travels inside a message is open, so that
//! adding a value never makes a stored replay unparseable for an older
//! reader. Where code must decide something on an unknown value, the type's
//! documentation says what to assume (for example an unknown
//! [`ItemStatus`](crate::model::ItemStatus) is not final and an unknown
//! [`Scope`](crate::model::Scope) grants nothing). Enums that only appear in
//! the generated tables (such as [`Durability`](crate::events::Durability))
//! and the JSON-RPC envelope stay closed.

use serde_json::{Map, Value};

/// The data of a union variant this version of the protocol does not know.
///
/// Holds the raw tag and the other fields of the object, so the value can be
/// shown as a neutral placeholder and written back unchanged.
#[derive(Debug, Clone, PartialEq)]
pub struct UnknownVariant {
    /// The tag value as received, for example `"video"` for a content block
    /// with `"type": "video"`.
    pub tag: String,
    /// For internally tagged unions: every field of the object except the
    /// tag. For adjacently tagged unions (events): the single entry `"data"`
    /// holding the content, when it was present.
    pub fields: Map<String, Value>,
}

/// Builds the description of an open enum: the type's own doc followed by one
/// line per known value.
#[doc(hidden)]
pub fn enum_description(doc: &str, values: &[(&str, String)]) -> String {
    let mut out = doc.trim().to_owned();
    out.push_str("\n\nOpen enum: readers must accept values not listed here.\n");
    for (value, vdoc) in values {
        out.push_str("\n- `");
        out.push_str(value);
        out.push('`');
        let vdoc = vdoc.trim();
        if !vdoc.is_empty() {
            out.push_str(": ");
            out.push_str(&vdoc.replace('\n', " "));
        }
    }
    out
}

/// Joins `#[doc]` attribute fragments into one string.
#[doc(hidden)]
pub fn join_doc(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|p| p.strip_prefix(' ').unwrap_or(p))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

/// Declares an open string enum. See the module documentation.
///
/// ```ignore
/// open_enum! {
///     /// What kind of tool a call is.
///     pub enum ToolKind {
///         /// Reads files.
///         Read = "read",
///     }
/// }
/// ```
///
/// An optional `#[default = Variant]` line after the doc comment implements
/// `Default`.
#[macro_export]
#[doc(hidden)]
macro_rules! open_enum {
    (
        $(#[doc = $doc:literal])*
        $(#[default = $default:ident])?
        pub enum $name:ident {
            $( $(#[doc = $vdoc:literal])* $variant:ident = $value:literal, )+
        }
    ) => {
        $(#[doc = $doc])*
        ///
        /// Open enum: an unknown value deserialises to `Unknown` and is kept.
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name {
            $( $(#[doc = $vdoc])* $variant, )+
            /// A value this version does not know, kept as received.
            Unknown(String),
        }

        impl $name {
            /// Every known value, in declaration order.
            pub const KNOWN: &'static [&'static str] = &[$($value),+];

            /// The wire string for this value.
            pub fn as_str(&self) -> &str {
                match self {
                    $( Self::$variant => $value, )+
                    Self::Unknown(s) => s.as_str(),
                }
            }

            /// Parses a wire string. Never fails: unknown strings become `Unknown`.
            pub fn parse(s: &str) -> Self {
                match s {
                    $( $value => Self::$variant, )+
                    other => Self::Unknown(other.to_owned()),
                }
            }

            /// True for every value except `Unknown`.
            pub fn is_known(&self) -> bool {
                !matches!(self, Self::Unknown(_))
            }
        }

        $(
            impl Default for $name {
                fn default() -> Self {
                    Self::$default
                }
            }
        )?

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = ::std::convert::Infallible;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Ok(Self::parse(s))
            }
        }

        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                Self::parse(s)
            }
        }

        impl ::serde::Serialize for $name {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> ::serde::Deserialize<'de> for $name {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = <String as ::serde::Deserialize>::deserialize(d)?;
                Ok(Self::parse(&s))
            }
        }

        impl ::schemars::JsonSchema for $name {
            fn schema_name() -> ::std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(_: &mut ::schemars::SchemaGenerator) -> ::schemars::Schema {
                let doc = $crate::open::join_doc(&[$($doc),*]);
                let values: &[(&str, String)] = &[
                    $( ($value, $crate::open::join_doc(&[$($vdoc),*])), )+
                ];
                ::schemars::json_schema!({
                    "description": $crate::open::enum_description(&doc, values),
                    "x-open-enum": true,
                    "anyOf": [
                        { "type": "string", "enum": [$($value),+] },
                        { "type": "string" }
                    ]
                })
            }
        }
    };
}

/// Declares an open tagged union. See the module documentation.
///
/// Internally tagged (`#[tag = "kind"]`): the tag sits next to the variant
/// struct's own fields. Adjacently tagged (`#[tag = "type", content =
/// "data"]`): the variant struct is nested under the content key; an absent
/// or `null` content, or an empty array (an empty Lua table), parses as `{}`.
#[macro_export]
#[doc(hidden)]
macro_rules! open_union {
    (
        $(#[doc = $doc:literal])*
        #[tag = $tag:literal $(, content = $content:literal)?]
        pub enum $name:ident {
            $( $(#[doc = $vdoc:literal])* $variant:ident = $value:literal ($body:ty), )+
        }
    ) => {
        $crate::open_union! {
            @impl [$($content)?]
            $(#[doc = $doc])*
            #[tag = $tag]
            pub enum $name {
                $( $(#[doc = $vdoc])* $variant = $value ($body), )+
            }
        }
    };
    (
        @impl $content:tt
        $(#[doc = $doc:literal])*
        #[tag = $tag:literal]
        pub enum $name:ident {
            $( $(#[doc = $vdoc:literal])* $variant:ident = $value:literal ($body:ty), )+
        }
    ) => {
        $(#[doc = $doc])*
        ///
        /// Open union: an unknown tag deserialises to `Unknown` and is kept.
        #[derive(Debug, Clone, PartialEq)]
        pub enum $name {
            $( $(#[doc = $vdoc])* $variant($body), )+
            /// A variant this version does not know, kept as received.
            Unknown($crate::open::UnknownVariant),
        }

        impl $name {
            /// The tag key on the wire.
            pub const TAG: &'static str = $tag;
            /// Every known tag value, in declaration order.
            pub const KNOWN: &'static [&'static str] = &[$($value),+];

            /// The tag value of this variant as it appears on the wire.
            pub fn tag(&self) -> &str {
                match self {
                    $( Self::$variant(_) => $value, )+
                    Self::Unknown(u) => u.tag.as_str(),
                }
            }

            /// True for every variant except `Unknown`.
            pub fn is_known(&self) -> bool {
                !matches!(self, Self::Unknown(_))
            }
        }

        $(
            impl From<$body> for $name {
                fn from(v: $body) -> Self {
                    Self::$variant(v)
                }
            }
        )+

        impl ::serde::Serialize for $name {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                use ::serde::ser::Error as _;
                let (tag, body, unknown): (&str, ::serde_json::Value, bool) = match self {
                    $( Self::$variant(v) => (
                        $value,
                        ::serde_json::to_value(v).map_err(S::Error::custom)?,
                        false,
                    ), )+
                    Self::Unknown(u) => (
                        u.tag.as_str(),
                        ::serde_json::Value::Object(u.fields.clone()),
                        true,
                    ),
                };
                let map = $crate::open::__wrap(
                    Self::TAG,
                    $crate::open_union!(@content $content),
                    tag,
                    body,
                    unknown,
                )
                .map_err(S::Error::custom)?;
                ::serde::Serialize::serialize(&map, s)
            }
        }

        impl<'de> ::serde::Deserialize<'de> for $name {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                use ::serde::de::Error as _;
                let map = <::serde_json::Map<String, ::serde_json::Value> as ::serde::Deserialize>::deserialize(d)?;
                let (tag, body, rest) = $crate::open::__unwrap(
                    Self::TAG,
                    $crate::open_union!(@content $content),
                    map,
                )
                .map_err(D::Error::custom)?;
                match tag.as_str() {
                    $( $value => ::serde_json::from_value::<$body>(body)
                        .map(Self::$variant)
                        .map_err(|e| D::Error::custom(format!(
                            "invalid `{}` {}: {e}", $value, stringify!($name)
                        ))), )+
                    _ => Ok(Self::Unknown($crate::open::UnknownVariant { tag, fields: rest })),
                }
            }
        }

        impl ::schemars::JsonSchema for $name {
            fn schema_name() -> ::std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(g: &mut ::schemars::SchemaGenerator) -> ::schemars::Schema {
                let doc = $crate::open::join_doc(&[$($doc),*]);
                let variants = vec![
                    $( $crate::open::__variant_schema(
                        Self::TAG,
                        $crate::open_union!(@content $content),
                        $value,
                        &$crate::open::join_doc(&[$($vdoc),*]),
                        g.subschema_for::<$body>(),
                    ), )+
                ];
                $crate::open::__union_schema(
                    Self::TAG,
                    $crate::open_union!(@content $content),
                    &doc,
                    variants,
                )
            }
        }
    };
    (@content [$content:literal]) => { Some($content) };
    (@content []) => { None };
}

/// Builds the wire object for a union value. Used by [`open_union!`](crate::open_union).
#[doc(hidden)]
pub fn __wrap(
    tag_key: &str,
    content_key: Option<&str>,
    tag: &str,
    body: Value,
    unknown: bool,
) -> Result<Map<String, Value>, String> {
    let mut map = Map::new();
    map.insert(tag_key.to_owned(), Value::String(tag.to_owned()));
    match (content_key, body) {
        (Some(_), Value::Object(fields)) if unknown => {
            // An unknown adjacently tagged variant keeps its content under the
            // content key inside `fields`.
            map.extend(fields);
        }
        (Some(ck), body) => {
            map.insert(ck.to_owned(), body);
        }
        (None, Value::Object(fields)) => {
            for (k, v) in fields {
                if k != tag_key {
                    map.insert(k, v);
                }
            }
        }
        (None, other) => {
            return Err(format!(
                "union variant must serialise to an object, got {other}"
            ));
        }
    }
    Ok(map)
}

/// Splits a received object into (tag, body to parse, fields to keep for an
/// unknown variant). Used by [`open_union!`](crate::open_union).
#[doc(hidden)]
pub fn __unwrap(
    tag_key: &str,
    content_key: Option<&str>,
    mut map: Map<String, Value>,
) -> Result<(String, Value, Map<String, Value>), String> {
    let tag = match map.remove(tag_key) {
        Some(Value::String(s)) => s,
        Some(other) => return Err(format!("`{tag_key}` must be a string, got {other}")),
        None => return Err(format!("missing tag field `{tag_key}`")),
    };
    match content_key {
        Some(ck) => {
            let mut rest = Map::new();
            let body = match map.remove(ck) {
                None | Some(Value::Null) => Value::Object(Map::new()),
                // An empty Lua table encodes as `[]`.
                Some(Value::Array(a)) if a.is_empty() => {
                    rest.insert(ck.to_owned(), Value::Array(a));
                    Value::Object(Map::new())
                }
                Some(v) => {
                    rest.insert(ck.to_owned(), v.clone());
                    v
                }
            };
            Ok((tag, body, rest))
        }
        None => Ok((tag, Value::Object(map.clone()), map)),
    }
}

/// Schema of one known variant. Used by [`open_union!`](crate::open_union).
#[doc(hidden)]
pub fn __variant_schema(
    tag_key: &str,
    content_key: Option<&str>,
    tag: &str,
    doc: &str,
    body: schemars::Schema,
) -> Value {
    let tag_schema = serde_json::json!({ "type": "string", "const": tag });
    let mut out = Map::new();
    if !doc.is_empty() {
        out.insert("description".into(), doc.into());
    }
    match content_key {
        Some(ck) => {
            let mut props = Map::new();
            props.insert(tag_key.into(), tag_schema);
            props.insert(ck.into(), body.to_value());
            out.insert("type".into(), "object".into());
            out.insert("properties".into(), Value::Object(props));
            out.insert("required".into(), serde_json::json!([tag_key, ck]));
        }
        None => {
            let mut props = Map::new();
            props.insert(tag_key.into(), tag_schema);
            out.insert(
                "allOf".into(),
                serde_json::json!([
                    { "type": "object", "properties": props, "required": [tag_key] },
                    body.to_value(),
                ]),
            );
        }
    }
    Value::Object(out)
}

/// Schema of the whole union. Used by [`open_union!`](crate::open_union).
#[doc(hidden)]
pub fn __union_schema(
    tag_key: &str,
    content_key: Option<&str>,
    doc: &str,
    mut variants: Vec<Value>,
) -> schemars::Schema {
    let mut props = Map::new();
    props.insert(tag_key.into(), serde_json::json!({ "type": "string" }));
    if let Some(ck) = content_key {
        props.insert(ck.into(), Value::Bool(true));
    }
    variants.push(serde_json::json!({
        "description": "A variant this version does not know. Readers skip it or show a neutral placeholder.",
        "x-unknown-variant": true,
        "type": "object",
        "properties": props,
        "required": [tag_key],
    }));
    let desc = format!(
        "{}\n\nOpen union tagged by `{tag_key}`: readers must accept tags not listed here.",
        doc.trim()
    );
    schemars::json_schema!({
        "description": desc,
        "x-open-union": tag_key,
        "anyOf": variants,
    })
}
