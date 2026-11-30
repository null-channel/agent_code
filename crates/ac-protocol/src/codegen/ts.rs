//! TypeScript types from the JSON Schema `$defs`.
//!
//! Handles exactly the subset of JSON Schema the protocol types produce:
//! objects with `properties`/`required`/`additionalProperties`, arrays,
//! `$ref`, `const`, `enum`, `allOf` (intersection), `anyOf`/`oneOf` (union),
//! nullable types, and the markers from [`crate::open`] (`x-open-enum`,
//! `x-unknown-variant`) and [`crate::ids`] (`x-id-prefix`).
//!
//! Mapping rules:
//! - an optional property (not in `required`) becomes `name?: T` with `null`
//!   stripped from `T`, since senders omit absent values;
//! - a required nullable property keeps `| null`;
//! - an open enum becomes `"a" | "b" | (string & {})`;
//! - an open union drops its unknown-variant fallback, so it stays a
//!   discriminated union (readers still need a `default` branch);
//! - an identifier becomes a template literal type such as `` `ses_${string}` ``.

use serde_json::{Map, Value};

use super::HEADER;

/// Renders `types.ts`.
pub(super) fn types_file(defs: &Map<String, Value>) -> String {
    let mut names: Vec<&String> = defs.keys().collect();
    names.sort();
    let mut out = String::from(HEADER);
    out.push_str("// Every wire type of the agentcode protocol. See docs/protocol.md.\n");
    for name in names {
        let Some(schema) = defs.get(name) else {
            continue;
        };
        out.push('\n');
        out.push_str(&doc_comment(description(schema), ""));
        if is_plain_object(schema) {
            out.push_str(&format!(
                "export interface {name} {}\n",
                object_literal(schema, "")
            ));
        } else if let Some(members) = top_level_union(schema) {
            out.push_str(&format!("export type {name} =\n"));
            for (doc, ty) in members {
                out.push_str(&doc_comment(doc, "  "));
                out.push_str(&format!("  | {ty}\n"));
            }
            // Replace the final newline with the terminator.
            out.pop();
            out.push_str(";\n");
        } else {
            out.push_str(&format!(
                "export type {name} = {};\n",
                ts_type(schema, "", false)
            ));
        }
    }
    out
}

fn description(s: &Value) -> Option<&str> {
    s.get("description").and_then(Value::as_str)
}

/// A JSDoc block, or nothing.
fn doc_comment(doc: Option<&str>, indent: &str) -> String {
    let Some(doc) = doc.map(str::trim).filter(|d| !d.is_empty()) else {
        return String::new();
    };
    let doc = doc.replace("*/", "*\\/");
    let lines: Vec<&str> = doc.lines().collect();
    if lines.len() == 1 {
        return format!("{indent}/** {} */\n", lines[0]);
    }
    let mut out = format!("{indent}/**\n");
    for l in lines {
        if l.trim().is_empty() {
            out.push_str(&format!("{indent} *\n"));
        } else {
            out.push_str(&format!("{indent} * {l}\n"));
        }
    }
    out.push_str(&format!("{indent} */\n"));
    out
}

fn obj(s: &Value) -> Option<&Map<String, Value>> {
    s.as_object()
}

fn has_props(s: &Value) -> bool {
    s.get("properties")
        .and_then(Value::as_object)
        .is_some_and(|p| !p.is_empty())
}

/// An object schema with properties and nothing that would need an
/// intersection: rendered as an `interface`.
fn is_plain_object(s: &Value) -> bool {
    has_props(s)
        && ["$ref", "allOf", "anyOf", "oneOf"]
            .iter()
            .all(|k| s.get(k).is_none())
        && s.get("additionalProperties")
            .is_none_or(|a| a == &Value::Bool(false))
}

fn is_null(s: &Value) -> bool {
    s.get("type").and_then(Value::as_str) == Some("null")
}

fn is_unknown_variant(s: &Value) -> bool {
    s.get("x-unknown-variant") == Some(&Value::Bool(true))
}

/// The empty schema `{}` (matches anything) that schemars adds to optional
/// flattened unions.
fn is_empty_schema(s: &Value) -> bool {
    obj(s).is_some_and(Map::is_empty)
}

/// The members of a union, minus the unknown-variant fallback and the
/// empty schema; `null` members are dropped unless `keep_null`.
fn union_members(s: &Value, keep_null: bool) -> Option<Vec<&Value>> {
    let list = s
        .get("anyOf")
        .or_else(|| s.get("oneOf"))
        .and_then(Value::as_array)?;
    Some(
        list.iter()
            .filter(|m| !is_unknown_variant(m) && !is_empty_schema(m))
            .filter(|m| keep_null || !is_null(m))
            .collect(),
    )
}

/// For a definition that is only a union, each member with its doc.
fn top_level_union(s: &Value) -> Option<Vec<(Option<&str>, String)>> {
    if has_props(s) || s.get("$ref").is_some() || s.get("allOf").is_some() {
        return None;
    }
    if s.get("x-open-enum").is_some() || s.get("x-id-prefix").is_some() {
        return None;
    }
    let members = union_members(s, true)?;
    Some(
        members
            .into_iter()
            .map(|m| (description(m), paren(&ts_type(m, "  ", false))))
            .collect(),
    )
}

/// Wraps unions and intersections in parentheses for use inside another
/// union, intersection or array.
fn paren(t: &str) -> String {
    let nested = t.contains(" | ") || t.contains(" & ") || t.contains("\n  | ");
    if nested && !(t.starts_with('(') && t.ends_with(')')) {
        format!("({t})")
    } else {
        t.to_owned()
    }
}

fn ref_name(r: &str) -> String {
    r.rsplit('/').next().unwrap_or(r).to_owned()
}

fn literal(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "never".to_owned())
}

fn is_identifier(k: &str) -> bool {
    let mut chars = k.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn prop_key(k: &str) -> String {
    if is_identifier(k) {
        k.to_owned()
    } else {
        literal(&Value::String(k.to_owned()))
    }
}

/// An object literal type from `properties` / `required`.
fn object_literal(s: &Value, indent: &str) -> String {
    let empty = Map::new();
    let props = s
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let required: Vec<&str> = s
        .get("required")
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let inner = format!("{indent}  ");
    let mut keys: Vec<&String> = props.keys().collect();
    keys.sort();
    // Short undocumented objects (union tags) stay on one line.
    if keys.len() <= 2 && props.values().all(|p| description(p).is_none()) {
        let fields: Vec<String> = keys
            .iter()
            .filter_map(|k| props.get(*k).map(|p| (k, p)))
            .map(|(k, p)| {
                let req = required.contains(&k.as_str());
                let opt = if req { "" } else { "?" };
                format!("{}{opt}: {}", prop_key(k), ts_type(p, &inner, req))
            })
            .collect();
        let line = format!("{{ {} }}", fields.join("; "));
        if line.len() <= 80 && !line.contains('\n') {
            return line;
        }
    }
    let mut out = String::from("{\n");
    for k in keys {
        let Some(p) = props.get(k) else { continue };
        let req = required.contains(&k.as_str());
        out.push_str(&doc_comment(description(p), &inner));
        let opt = if req { "" } else { "?" };
        out.push_str(&format!(
            "{inner}{}{opt}: {};\n",
            prop_key(k),
            ts_type(p, &inner, req)
        ));
    }
    out.push_str(indent);
    out.push('}');
    out
}

/// Formats a union: one line when short, otherwise one member per line.
fn format_union(members: Vec<String>, indent: &str) -> String {
    let members: Vec<String> = members.iter().map(|m| paren(m)).collect();
    let one_line = members.join(" | ");
    if one_line.len() <= 80 && !one_line.contains('\n') {
        return one_line;
    }
    let mut out = String::from("(\n");
    for m in members {
        out.push_str(&format!("{indent}  | {m}\n"));
    }
    out.push_str(indent);
    out.push(')');
    out
}

fn primitive(t: &str, s: &Value, indent: &str) -> String {
    match t {
        "string" => "string".to_owned(),
        "integer" | "number" => "number".to_owned(),
        "boolean" => "boolean".to_owned(),
        "null" => "null".to_owned(),
        "array" => match s.get("items") {
            Some(items) => format!("{}[]", paren(&ts_type(items, indent, false))),
            None => "unknown[]".to_owned(),
        },
        "object" => "Record<string, unknown>".to_owned(),
        _ => "unknown".to_owned(),
    }
}

/// The TypeScript type for a schema. `keep_null` keeps `null` members (for
/// required properties); otherwise they are stripped.
pub(super) fn ts_type(s: &Value, indent: &str, keep_null: bool) -> String {
    let Some(o) = obj(s) else {
        return if s == &Value::Bool(false) {
            "never".to_owned()
        } else {
            "unknown".to_owned()
        };
    };
    if let Some(prefix) = o.get("x-id-prefix").and_then(Value::as_str) {
        return format!("`{prefix}${{string}}`");
    }
    if o.get("x-open-enum").is_some() {
        let values = o
            .get("anyOf")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|f| f.get("enum"))
            .and_then(Value::as_array);
        let mut members: Vec<String> = values
            .map(|v| v.iter().map(literal).collect())
            .unwrap_or_default();
        members.push("(string & {})".to_owned());
        return members.join(" | ");
    }
    if let Some(c) = o.get("const") {
        return literal(c);
    }
    if let Some(e) = o.get("enum").and_then(Value::as_array) {
        let members: Vec<String> = e
            .iter()
            .filter(|v| keep_null || !v.is_null())
            .map(literal)
            .collect();
        return format_union(members, indent);
    }

    let mut parts: Vec<String> = Vec::new();
    if has_props(s) {
        parts.push(object_literal(s, indent));
    }
    match o.get("additionalProperties") {
        Some(Value::Bool(false)) | None => {}
        Some(Value::Bool(true)) if !has_props(s) => {
            parts.push("{ [key: string]: unknown }".to_owned());
        }
        Some(Value::Bool(true)) => {}
        Some(a) => parts.push(format!(
            "{{ [key: string]: {} }}",
            ts_type(a, indent, false)
        )),
    }
    if let Some(r) = o.get("$ref").and_then(Value::as_str) {
        parts.push(ref_name(r));
    }
    if let Some(all) = o.get("allOf").and_then(Value::as_array) {
        for a in all {
            parts.push(paren(&ts_type(a, indent, false)));
        }
    }
    if let Some(members) = union_members(s, keep_null) {
        let rendered: Vec<String> = members
            .into_iter()
            .map(|m| ts_type(m, &format!("{indent}  "), keep_null))
            .collect();
        let u = format_union(rendered, indent);
        parts.push(if parts.is_empty() { u } else { paren(&u) });
    }
    if parts.is_empty() {
        return match o.get("type") {
            Some(Value::String(t)) if t == "object" => "Record<string, never>".to_owned(),
            Some(Value::String(t)) => primitive(t, s, indent),
            Some(Value::Array(ts)) => {
                let members: Vec<String> = ts
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|t| keep_null || *t != "null")
                    .map(|t| primitive(t, s, indent))
                    .collect();
                format_union(members, indent)
            }
            _ => "unknown".to_owned(),
        };
    }
    if parts.len() == 1 {
        return parts.remove(0);
    }
    parts.join(" & ")
}
