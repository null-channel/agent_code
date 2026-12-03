//! Canonical JSON encoding for request bodies.
//!
//! Every provider sends its body in one canonical form: object keys sorted
//! (by byte order) at every depth, array order untouched, no whitespace.
//! The bytes therefore do not depend on the order a caller built a value
//! in (tool input schemas arrive from MCP servers and callers in any
//! order) nor on whether `serde_json`'s `preserve_order` feature is on in
//! this build (Cargo unifies features across the workspace, so it is on in
//! some builds and off in others). Prompt caching relies on the request
//! prefix being byte-stable from one call to the next.
//!
//! The one exemption is [`Node::Raw`]: provider payloads that must be
//! replayed byte-for-byte (stored native assistant messages and opaque
//! reasoning blocks) are written verbatim, never parsed, re-ordered or
//! re-encoded, because a provider may treat any change to them as edited
//! history.

use serde::Serialize;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::error::LlmError;

/// A body under construction: plain JSON values, which are canonicalised,
/// and raw payloads, which are written verbatim.
#[derive(Debug)]
pub(crate) enum Node {
    /// Any JSON value; its object keys are sorted at every depth.
    Value(Value),
    /// A replayed provider payload, written byte-for-byte.
    Raw(Box<RawValue>),
    /// An array whose items may be raw.
    Array(Vec<Node>),
    /// An object whose members may be raw; keys are sorted when written.
    Object(Vec<(String, Node)>),
}

impl Node {
    /// An object from a serialisable head (a struct or map) plus members
    /// that may hold raw payloads. Members of `extra` replace head members
    /// of the same name.
    pub(crate) fn object_with<T: Serialize>(
        head: &T,
        extra: Vec<(&str, Node)>,
    ) -> Result<Node, LlmError> {
        let head = serde_json::to_value(head).map_err(encode_err)?;
        let Value::Object(map) = head else {
            return Err(LlmError::InvalidRequest(
                "request head is not a JSON object".to_owned(),
            ));
        };
        let mut members: Vec<(String, Node)> = map
            .into_iter()
            .filter(|(k, _)| !extra.iter().any(|(e, _)| e == k))
            .map(|(k, v)| (k, Node::Value(v)))
            .collect();
        members.extend(extra.into_iter().map(|(k, v)| (k.to_owned(), v)));
        Ok(Node::Object(members))
    }
}

fn encode_err(e: serde_json::Error) -> LlmError {
    LlmError::InvalidRequest(format!("could not encode request: {e}"))
}

/// Encodes a node canonically.
pub(crate) fn to_string(node: &Node) -> Result<String, LlmError> {
    let mut out = String::new();
    write_node(node, &mut out)?;
    Ok(out)
}

/// Encodes a plain JSON value canonically.
pub(crate) fn value_to_string(v: &Value) -> Result<String, LlmError> {
    let mut out = String::new();
    write_value(v, &mut out)?;
    Ok(out)
}

/// A plain JSON value as a canonical raw value, for building content that
/// is later stored and replayed verbatim.
pub(crate) fn to_raw(v: &Value) -> Result<Box<RawValue>, LlmError> {
    RawValue::from_string(value_to_string(v)?).map_err(encode_err)
}

fn write_node(node: &Node, out: &mut String) -> Result<(), LlmError> {
    match node {
        Node::Value(v) => write_value(v, out),
        Node::Raw(r) => {
            out.push_str(r.get());
            Ok(())
        }
        Node::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_node(item, out)?;
            }
            out.push(']');
            Ok(())
        }
        Node::Object(members) => {
            let mut sorted: Vec<&(String, Node)> = members.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (i, (k, v)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).map_err(encode_err)?);
                out.push(':');
                write_node(v, out)?;
            }
            out.push('}');
            Ok(())
        }
    }
}

fn write_value(v: &Value, out: &mut String) -> Result<(), LlmError> {
    match v {
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(item, out)?;
            }
            out.push(']');
            Ok(())
        }
        Value::Object(map) => {
            let mut sorted: Vec<(&String, &Value)> = map.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (i, (k, v)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).map_err(encode_err)?);
                out.push(':');
                write_value(v, out)?;
            }
            out.push('}');
            Ok(())
        }
        scalar => write_scalar(scalar, out),
    }
}

/// Null, booleans, numbers and strings have one encoding whatever the
/// feature set, so `serde_json` writes them.
fn write_scalar(v: &Value, out: &mut String) -> Result<(), LlmError> {
    out.push_str(&serde_json::to_string(v).map_err(encode_err)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sorts_keys_at_every_depth_and_keeps_array_order() {
        let v = json!({"b": [3, {"z": 1, "a": 2}, 1], "a": {"y": null, "x": "s\"q"}});
        assert_eq!(
            value_to_string(&v).unwrap(),
            r#"{"a":{"x":"s\"q","y":null},"b":[3,{"a":2,"z":1},1]}"#
        );
    }

    #[test]
    fn raw_payloads_are_written_verbatim() {
        let raw = RawValue::from_string(r#"{"z":1, "a":2.50}"#.to_owned()).unwrap();
        let node = Node::object_with(
            &json!({"m": 1, "c": 2}),
            vec![("b", Node::Array(vec![Node::Raw(raw)]))],
        )
        .unwrap();
        assert_eq!(
            to_string(&node).unwrap(),
            r#"{"b":[{"z":1, "a":2.50}],"c":2,"m":1}"#
        );
    }
}
