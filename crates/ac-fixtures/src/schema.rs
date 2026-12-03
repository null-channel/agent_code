//! Checking transcripts against the generated JSON Schema in `schema/`.
//!
//! A small validator for what a conforming sender writes: types, `const`,
//! `enum`, `minimum`, `$ref`, `allOf`, unions (open unions by their tag), required
//! properties, `additionalProperties`, `items`, identifier prefixes, and no
//! optional property written as `null`.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use serde_json::{Map, Value};

use crate::format::{Direction, Record, Transcript};

/// The generated schema files, loaded.
#[derive(Debug, Clone)]
pub struct Schema {
    defs: Map<String, Value>,
    /// Method name to (params type, result type).
    methods: HashMap<String, (String, String)>,
}

/// Why the schema files did not load.
#[derive(Debug, thiserror::Error)]
#[error("{path}: {message}")]
pub struct SchemaError {
    /// The file.
    pub path: std::path::PathBuf,
    /// What went wrong.
    pub message: String,
}

fn read_json(path: &Path) -> Result<Value, SchemaError> {
    let err = |message: String| SchemaError {
        path: path.to_path_buf(),
        message,
    };
    let text = std::fs::read_to_string(path).map_err(|e| err(e.to_string()))?;
    serde_json::from_str(&text).map_err(|e| err(e.to_string()))
}

impl Schema {
    /// Loads `protocol.schema.json` and `methods.json` from a directory.
    pub fn load(dir: &Path) -> Result<Self, SchemaError> {
        let missing = |file: &str, what: &str| SchemaError {
            path: dir.join(file),
            message: format!("no {what}"),
        };
        let protocol = read_json(&dir.join("protocol.schema.json"))?;
        let defs = protocol
            .get("$defs")
            .and_then(Value::as_object)
            .cloned()
            .ok_or_else(|| missing("protocol.schema.json", "$defs"))?;
        let methods_json = read_json(&dir.join("methods.json"))?;
        let mut methods = HashMap::new();
        for m in methods_json
            .get("client_methods")
            .and_then(Value::as_array)
            .ok_or_else(|| missing("methods.json", "client_methods"))?
        {
            let field = |k: &str| {
                m.get(k)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            methods.insert(field("name"), (field("params"), field("result")));
        }
        Ok(Self { defs, methods })
    }

    /// The params and result type names of a client method.
    pub fn method_types(&self, method: &str) -> Option<&(String, String)> {
        self.methods.get(method)
    }

    /// Validates a value against a named definition; returns the problems.
    pub fn validate(&self, v: &Value, type_name: &str) -> Vec<String> {
        let mut errs = Vec::new();
        match self.defs.get(type_name) {
            Some(s) => self.check(v, s, type_name, &mut errs),
            None => errs.push(format!("no schema definition `{type_name}`")),
        }
        errs
    }

    fn resolve(&self, r: &str) -> Option<&Value> {
        self.defs.get(r.rsplit('/').next().unwrap_or(r))
    }

    fn check(&self, v: &Value, s: &Value, path: &str, errs: &mut Vec<String>) {
        let Some(o) = s.as_object() else {
            if s == &Value::Bool(false) {
                errs.push(format!("{path}: no value allowed"));
            }
            return;
        };
        if let Some(r) = o.get("$ref").and_then(Value::as_str) {
            match self.resolve(r) {
                Some(t) => self.check(v, t, path, errs),
                None => errs.push(format!("{path}: dangling $ref {r}")),
            }
        }
        if let Some(c) = o.get("const")
            && v != c
        {
            errs.push(format!("{path}: expected {c}, got {v}"));
        }
        if let Some(e) = o.get("enum").and_then(Value::as_array)
            && !e.contains(v)
        {
            errs.push(format!("{path}: {v} is not one of {e:?}"));
        }
        // `x-id-prefix` comes with `pattern: ^<prefix>\S+$`: the prefix
        // and a non-empty body without whitespace.
        if let (Some(p), Some(x)) = (o.get("x-id-prefix").and_then(Value::as_str), v.as_str()) {
            let body = x.strip_prefix(p);
            if body.is_none_or(|b| b.is_empty() || b.chars().any(char::is_whitespace)) {
                errs.push(format!("{path}: `{x}` is not `{p}` and a body"));
            }
        }
        if let (Some(min), Some(x)) = (o.get("minimum").and_then(Value::as_f64), v.as_f64())
            && x < min
        {
            errs.push(format!("{path}: {v} is below the minimum {min}"));
        }
        self.check_type(v, o, path, errs);
        if let Some(all) = o.get("allOf").and_then(Value::as_array) {
            for a in all {
                self.check(v, a, path, errs);
            }
        }
        if let Some(members) = o
            .get("anyOf")
            .or_else(|| o.get("oneOf"))
            .and_then(Value::as_array)
        {
            self.check_union(v, o, members, path, errs);
        }
        if let Some(map) = v.as_object() {
            self.check_object(map, s, o, path, errs);
        }
        if let (Some(items), Some(arr)) = (o.get("items"), v.as_array()) {
            for (i, x) in arr.iter().enumerate() {
                self.check(x, items, &format!("{path}[{i}]"), errs);
            }
        }
    }

    fn check_type(&self, v: &Value, o: &Map<String, Value>, path: &str, errs: &mut Vec<String>) {
        let matches = |t: &str| match t {
            "string" => v.is_string(),
            "integer" => v.is_i64() || v.is_u64(),
            "number" => v.is_number(),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            "array" => v.is_array(),
            "object" => v.is_object(),
            _ => true,
        };
        match o.get("type") {
            Some(Value::String(t)) if !matches(t) => {
                errs.push(format!("{path}: expected {t}, got {v}"));
            }
            Some(Value::Array(ts)) if !ts.iter().filter_map(Value::as_str).any(matches) => {
                errs.push(format!("{path}: expected one of {ts:?}, got {v}"));
            }
            _ => {}
        }
    }

    fn check_union(
        &self,
        v: &Value,
        o: &Map<String, Value>,
        members: &[Value],
        path: &str,
        errs: &mut Vec<String>,
    ) {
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
            self.check(v, m, path, errs);
            return;
        }
        let results: Vec<Vec<String>> = members
            .iter()
            .map(|m| {
                let mut e = Vec::new();
                self.check(v, m, path, &mut e);
                e
            })
            .collect();
        if !results.iter().any(Vec::is_empty) {
            errs.push(format!("{path}: matches no member: {results:?}"));
        }
    }

    fn check_object(
        &self,
        map: &Map<String, Value>,
        s: &Value,
        o: &Map<String, Value>,
        path: &str,
        errs: &mut Vec<String>,
    ) {
        let required: BTreeSet<String> = s
            .get("required")
            .and_then(Value::as_array)
            .map(|r| {
                r.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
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
                    self.check(x, p, &sub, errs);
                }
                None => {
                    if let Some(a) = o.get("additionalProperties").filter(|a| a.is_object()) {
                        self.check(x, a, &sub, errs);
                    }
                }
            }
        }
    }
}

/// True for a schema that accepts any JSON.
fn is_opaque(s: &Value) -> bool {
    s == &Value::Bool(true)
        || s.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "description" | "default" | "title"))
        })
}

/// Validates every message of a transcript: each envelope, request params
/// by method, response results by the method of the request they answer,
/// errors, and events. Returns the problems, each naming its record.
pub fn check_transcript(schema: &Schema, t: &Transcript) -> Vec<String> {
    let mut errs = Vec::new();
    let mut pending: HashMap<(String, u32, String), String> = HashMap::new();
    for (i, r) in t.records.iter().enumerate() {
        let Record::Message(m) = r else { continue };
        let msg = &m.message;
        let at = |e: String| format!("{} record {}: {e}", t.header.scenario, i + 2);
        let id_key = msg
            .get("id")
            .map(|id| (m.client.clone(), m.conn, id.to_string()));
        match (m.dir, msg.get("method").and_then(Value::as_str)) {
            (Direction::ToServer, Some(method)) => {
                errs.extend(schema.validate(msg, "RpcRequest").into_iter().map(at));
                // An unknown method (the errors scenario) has no params type.
                if let Some((params, _)) = schema.method_types(method) {
                    let p = msg
                        .get("params")
                        .cloned()
                        .unwrap_or(Value::Object(Map::new()));
                    errs.extend(schema.validate(&p, params).into_iter().map(at));
                }
                if let Some(k) = id_key {
                    pending.insert(k, method.to_owned());
                }
            }
            (Direction::ToClient, Some(method)) => {
                errs.extend(schema.validate(msg, "RpcNotification").into_iter().map(at));
                if method == ac_protocol::events::EVENT_METHOD {
                    let p = msg.get("params").cloned().unwrap_or(Value::Null);
                    errs.extend(schema.validate(&p, "Event").into_iter().map(at));
                } else {
                    errs.push(at(format!("unexpected notification `{method}`")));
                }
            }
            (Direction::ToClient, None) => {
                errs.extend(schema.validate(msg, "RpcResponse").into_iter().map(at));
                let method = id_key.and_then(|k| pending.remove(&k));
                if let Some(e) = msg.get("error") {
                    errs.extend(schema.validate(e, "ErrorObject").into_iter().map(at));
                } else if let Some(result) = msg.get("result") {
                    match method.as_deref().and_then(|m| schema.method_types(m)) {
                        Some((_, rt)) => {
                            errs.extend(schema.validate(result, rt).into_iter().map(at))
                        }
                        None => errs.push(at("a result for an unknown request".into())),
                    }
                }
            }
            (Direction::ToServer, None) => errs.push(at("the client sent a non-request".into())),
        }
    }
    errs
}
