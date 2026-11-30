//! A small JSON Schema validator for what the Rust types write.

use serde_json::{Map, Value};

use super::{is_opaque, required_of, resolve};

/// Checks a value the Rust types wrote against its schema: types, `const`,
/// `enum`, required properties, and that no optional property was written as
/// `null` (the writer omits `None`). Open unions are checked against the
/// member their tag names. Returns the problems found.
pub fn validate_written(v: &Value, s: &Value, defs: &Map<String, Value>) -> Vec<String> {
    let mut errs = Vec::new();
    validate(v, s, defs, "$", &mut errs);
    errs
}

fn type_matches(v: &Value, t: &str) -> bool {
    match t {
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => true,
    }
}

fn validate(v: &Value, s: &Value, defs: &Map<String, Value>, path: &str, errs: &mut Vec<String>) {
    let Some(o) = s.as_object() else {
        if s == &Value::Bool(false) {
            errs.push(format!("{path}: no value allowed"));
        }
        return;
    };
    if let Some(r) = o.get("$ref").and_then(Value::as_str) {
        validate(v, resolve(defs, r), defs, path, errs);
    }
    if let Some(c) = o.get("const")
        && v != c
    {
        errs.push(format!("{path}: expected {c}, got {v}"));
    }
    if let Some(e) = o.get("enum").and_then(Value::as_array)
        && !e.contains(v)
    {
        errs.push(format!("{path}: {v} not in {e:?}"));
    }
    match o.get("type") {
        Some(Value::String(t)) if !type_matches(v, t) => {
            errs.push(format!("{path}: expected {t}, got {v}"));
        }
        Some(Value::Array(ts))
            if !ts
                .iter()
                .filter_map(Value::as_str)
                .any(|t| type_matches(v, t)) =>
        {
            errs.push(format!("{path}: expected one of {ts:?}, got {v}"));
        }
        _ => {}
    }
    if let Some(all) = o.get("allOf").and_then(Value::as_array) {
        for a in all {
            validate(v, a, defs, path, errs);
        }
    }
    if let Some(members) = o
        .get("anyOf")
        .or_else(|| o.get("oneOf"))
        .and_then(Value::as_array)
    {
        let tag_key = o.get("x-open-union").and_then(Value::as_str);
        let tagged = tag_key.and_then(|k| {
            let tag = v.get(k)?;
            members.iter().find(|m| {
                let props = m
                    .get("properties")
                    .or_else(|| m.get("allOf")?.get(0)?.get("properties"));
                props.and_then(|p| p.get(k)?.get("const")) == Some(tag)
            })
        });
        let tagged = tagged.or_else(|| {
            tag_key.and_then(|_| {
                members
                    .iter()
                    .find(|m| m.get("x-unknown-variant").is_some())
            })
        });
        if let Some(m) = tagged {
            validate(v, m, defs, path, errs);
        } else {
            let results: Vec<Vec<String>> = members
                .iter()
                .map(|m| {
                    let mut e = Vec::new();
                    validate(v, m, defs, path, &mut e);
                    e
                })
                .collect();
            if !results.iter().any(Vec::is_empty) {
                errs.push(format!("{path}: matches no member: {results:?}"));
            }
        }
    }
    if let Some(map) = v.as_object() {
        let required = required_of(s);
        for r in &required {
            if !map.contains_key(r) {
                errs.push(format!("{path}: required `{r}` missing"));
            }
        }
        let props = o.get("properties").and_then(Value::as_object);
        for (k, x) in map {
            let sub = format!("{path}.{k}");
            match props.and_then(|p| p.get(k)) {
                Some(p) => {
                    if x.is_null() && !required.contains(k) && !is_opaque(p) {
                        errs.push(format!("{sub}: optional field written as null"));
                    }
                    validate(x, p, defs, &sub, errs);
                }
                None => {
                    if let Some(a) = o.get("additionalProperties").filter(|a| a.is_object()) {
                        validate(x, a, defs, &sub, errs);
                    }
                }
            }
        }
    }
    if let (Some(items), Some(arr)) = (o.get("items"), v.as_array()) {
        for (i, x) in arr.iter().enumerate() {
            validate(x, items, defs, &format!("{path}[{i}]"), errs);
        }
    }
}
