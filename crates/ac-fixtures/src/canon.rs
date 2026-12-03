//! Canonical JSON: object keys sorted at every level, so a file is the same
//! whether `serde_json` was built with `preserve_order` (the whole
//! workspace) or without it (one crate alone).

use serde_json::Value;

/// One line of compact JSON with sorted keys.
pub fn compact(v: &Value) -> String {
    let mut out = String::new();
    write(v, None, 0, &mut out);
    out
}

/// Pretty JSON (two-space indent) with sorted keys and a final newline.
pub fn pretty(v: &Value) -> String {
    let mut out = String::new();
    write(v, Some(2), 0, &mut out);
    out.push('\n');
    out
}

/// A copy of `v` with object keys in sorted order (for comparisons that
/// print).
pub fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for k in keys {
                if let Some(x) = m.get(k) {
                    out.insert(k.clone(), sorted(x));
                }
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

fn scalar(v: &Value) -> String {
    // Scalars and strings serialise infallibly.
    serde_json::to_string(v).unwrap_or_default()
}

fn newline(indent: Option<usize>, depth: usize, out: &mut String) {
    if let Some(n) = indent {
        out.push('\n');
        out.push_str(&" ".repeat(n * depth));
    }
}

fn write(v: &Value, indent: Option<usize>, depth: usize, out: &mut String) {
    match v {
        Value::Object(m) if !m.is_empty() => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(indent, depth + 1, out);
                out.push_str(&scalar(&Value::String((*k).clone())));
                out.push(':');
                if indent.is_some() {
                    out.push(' ');
                }
                if let Some(x) = m.get(*k) {
                    write(x, indent, depth + 1, out);
                }
            }
            newline(indent, depth, out);
            out.push('}');
        }
        Value::Array(a) if !a.is_empty() => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(indent, depth + 1, out);
                write(x, indent, depth + 1, out);
            }
            newline(indent, depth, out);
            out.push(']');
        }
        Value::Object(_) => out.push_str("{}"),
        Value::Array(_) => out.push_str("[]"),
        other => out.push_str(&scalar(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_are_sorted_at_every_level() {
        let v = json!({"b": 1, "a": {"z": [3, {"y": 1, "x": 2}], "c": "s\n"}, "e": {}, "d": []});
        assert_eq!(
            compact(&v),
            r#"{"a":{"c":"s\n","z":[3,{"x":2,"y":1}]},"b":1,"d":[],"e":{}}"#
        );
        let p = pretty(&json!({"b": [1], "a": 2}));
        assert_eq!(p, "{\n  \"a\": 2,\n  \"b\": [\n    1\n  ]\n}\n");
        let back: Value = serde_json::from_str(&p).unwrap();
        assert_eq!(back, json!({"a": 2, "b": [1]}));
    }
}
