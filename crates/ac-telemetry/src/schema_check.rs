//! The check behind "a report can never contain free-form text"
//! (metrics.md section 2.4).
//!
//! [`check_closed_schema`] walks a JSON Schema and rejects anything through
//! which free-form data could travel:
//!
//! - a string that is not a closed enum (`enum` or `const`) and not one of
//!   the three fixed formats (install id, date, version) with its exact
//!   pattern;
//! - an object that accepts extra or arbitrary keys (map keys are strings
//!   too), or uses `patternProperties` or `propertyNames`;
//! - a schema that accepts anything (`true`, `{}`, or no `type`).

use serde_json::{Map, Value};

use crate::report::{DAY_PATTERN, INSTALL_ID_PATTERN, VERSION_PATTERN};

/// The fixed string formats a report may use, with the pattern each must
/// carry.
pub const ALLOWED_FORMATS: [(&str, &str); 3] = [
    ("uuid", INSTALL_ID_PATTERN),
    ("date", DAY_PATTERN),
    ("version", VERSION_PATTERN),
];

/// One place where a schema lets free-form data through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// JSON pointer-like path inside the schema.
    pub path: String,
    /// What is wrong.
    pub problem: String,
}

/// Checks a whole schema document (root and `$defs`). Returns every
/// violation found.
pub fn check_closed_schema(schema: &Value) -> Result<(), Vec<Violation>> {
    let mut out = Vec::new();
    let defs = schema.get("$defs").and_then(Value::as_object);
    walk(schema, "#", defs, &mut out);
    if let Some(defs) = defs {
        for (name, def) in defs {
            walk(def, &format!("#/$defs/{name}"), defs.into(), &mut out);
        }
    }
    if out.is_empty() { Ok(()) } else { Err(out) }
}

fn walk(s: &Value, path: &str, defs: Option<&Map<String, Value>>, out: &mut Vec<Violation>) {
    let mut bad = |problem: &str| {
        out.push(Violation {
            path: path.to_owned(),
            problem: problem.to_owned(),
        })
    };
    let obj = match s {
        Value::Bool(false) => return,
        Value::Bool(true) => return bad("schema `true` accepts any value"),
        Value::Object(o) => o,
        _ => return bad("not a schema"),
    };

    if let Some(r) = obj.get("$ref") {
        let target = r
            .as_str()
            .and_then(|r| r.strip_prefix("#/$defs/"))
            .and_then(|name| defs.and_then(|d| d.get(name)));
        if target.is_none() {
            bad("`$ref` does not resolve to a local definition");
        }
        // The definition itself is walked once, from the `$defs` loop.
        return;
    }

    for key in [
        "patternProperties",
        "propertyNames",
        "unevaluatedProperties",
    ] {
        if obj.contains_key(key) {
            bad(&format!("`{key}` lets arbitrary keys in"));
        }
    }

    let mut combined = false;
    for key in ["oneOf", "anyOf", "allOf"] {
        if let Some(list) = obj.get(key) {
            combined = true;
            match list.as_array() {
                Some(items) => {
                    for (i, sub) in items.iter().enumerate() {
                        walk(sub, &format!("{path}/{key}/{i}"), defs, out);
                    }
                }
                None => out.push(Violation {
                    path: path.to_owned(),
                    problem: format!("`{key}` is not a list"),
                }),
            }
        }
    }

    let closed_value = obj.contains_key("const") || obj.contains_key("enum");
    let types: Vec<&str> = match obj.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
        Some(_) => {
            return out.push(Violation {
                path: path.to_owned(),
                problem: "`type` is neither a string nor a list".into(),
            });
        }
        None => {
            if !combined && !closed_value {
                out.push(Violation {
                    path: path.to_owned(),
                    problem: "no `type`: accepts any value".into(),
                });
            }
            Vec::new()
        }
    };

    for t in types {
        match t {
            "string" => check_string(obj, path, out),
            "object" => check_object(obj, path, defs, out),
            "array" => match obj.get("items") {
                Some(items) => walk(items, &format!("{path}/items"), defs, out),
                None => out.push(Violation {
                    path: path.to_owned(),
                    problem: "array without `items` accepts any element".into(),
                }),
            },
            "integer" | "number" | "boolean" | "null" => {}
            other => out.push(Violation {
                path: path.to_owned(),
                problem: format!("unknown type `{other}`"),
            }),
        }
    }
}

fn check_string(obj: &Map<String, Value>, path: &str, out: &mut Vec<Violation>) {
    if obj.contains_key("const") || obj.contains_key("enum") {
        return;
    }
    let format = obj.get("format").and_then(Value::as_str);
    let pattern = obj.get("pattern").and_then(Value::as_str);
    let fixed = ALLOWED_FORMATS
        .iter()
        .any(|(f, p)| Some(*f) == format && Some(*p) == pattern);
    if !fixed {
        out.push(Violation {
            path: path.to_owned(),
            problem: format!(
                "free-form string (format {format:?}); only closed enums and the \
                 install id, date and version formats are allowed"
            ),
        });
    }
}

fn check_object(
    obj: &Map<String, Value>,
    path: &str,
    defs: Option<&Map<String, Value>>,
    out: &mut Vec<Violation>,
) {
    if obj.get("additionalProperties") != Some(&Value::Bool(false)) {
        out.push(Violation {
            path: path.to_owned(),
            problem: "object must set `additionalProperties: false` (map keys are free text)"
                .into(),
        });
    }
    if let Some(props) = obj.get("properties").and_then(Value::as_object) {
        for (name, sub) in props {
            walk(sub, &format!("{path}/properties/{name}"), defs, out);
        }
    }
}
