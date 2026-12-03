//! The promise of metrics.md section 2.4, checked on what is really sent.
//!
//! `no_free_strings.rs` proves the report's JSON Schema is closed. That is
//! only worth something if the schema describes what is serialised: a
//! flattened map or a hand-written `Serialize` could drift from it. These
//! tests serialise real reports (an empty one, one with every counter set,
//! and the bodies the server previews, sends and logs) and validate each
//! against the schema strictly:
//!
//! - every key present is one the schema names, at every depth, and every
//!   required key is present;
//! - every value has the schema's type, and integers fit the stated format;
//! - every string is a member of its closed set (`enum` / `const`) or one of
//!   the fixed formats in [`ALLOWED_FORMATS`] and matches that pattern; a
//!   string the schema leaves open is itself an error;
//! - a schema keyword the validator does not understand is an error, so a
//!   new constraint can never be ignored silently.
//!
//! Nothing here depends on the order of JSON object keys.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use ac_protocol::DriverKind;
use ac_protocol::methods::server::TelemetryLogParams;
use ac_protocol::model::agent::ClientKind;
use ac_store::Store;
use ac_telemetry::{ALLOWED_FORMATS, Counter, EnvOverride, InstallId, Report, Telemetry};
use common::{DAY1_MORNING, ManualClock, RecordingTransport, config};
use regex::Regex;
use serde_json::{Map, Value, json};
use time::macros::{date, datetime};
use url::Url;

/// Schema keywords the validator understands. Annotation-only keywords are
/// listed too; anything else fails the check.
const KNOWN_KEYWORDS: [&str; 18] = [
    "$schema",
    "$defs",
    "$ref",
    "title",
    "description",
    "type",
    "format",
    "pattern",
    "minimum",
    "maximum",
    "const",
    "enum",
    "oneOf",
    "anyOf",
    "allOf",
    "properties",
    "required",
    "additionalProperties",
];

struct Validator<'a> {
    defs: Option<&'a Map<String, Value>>,
    errors: Vec<String>,
}

/// Every way `value` departs from `schema`. Empty when it conforms.
fn validate(schema: &Value, value: &Value) -> Vec<String> {
    let mut v = Validator {
        defs: schema.get("$defs").and_then(Value::as_object),
        errors: Vec::new(),
    };
    v.check(schema, value, "");
    v.errors
}

impl<'a> Validator<'a> {
    fn fail(&mut self, path: &str, problem: impl Into<String>) {
        let at = if path.is_empty() { "<root>" } else { path };
        self.errors.push(format!("{at}: {}", problem.into()));
    }

    /// True when `value` conforms to `schema`, recording nothing.
    fn conforms(&self, schema: &Value, value: &Value) -> bool {
        let mut probe = Validator {
            defs: self.defs,
            errors: Vec::new(),
        };
        probe.check(schema, value, "");
        probe.errors.is_empty()
    }

    fn check(&mut self, schema: &Value, value: &Value, path: &str) {
        let Some(s) = schema.as_object() else {
            return self.fail(path, "schema is not an object (a boolean schema is open)");
        };
        let mut keys: Vec<&String> = s.keys().collect();
        keys.sort_unstable();
        for k in keys {
            if !KNOWN_KEYWORDS.contains(&k.as_str()) {
                self.fail(path, format!("unknown schema keyword `{k}`"));
            }
        }

        if let Some(r) = s.get("$ref") {
            let target = r
                .as_str()
                .and_then(|r| r.strip_prefix("#/$defs/"))
                .and_then(|name| self.defs.and_then(|d| d.get(name)));
            match target {
                Some(t) => self.check(t, value, path),
                None => self.fail(path, format!("unresolved `$ref` {r}")),
            }
            return;
        }

        if let Some(all) = s.get("allOf").and_then(Value::as_array) {
            for sub in all {
                self.check(sub, value, path);
            }
        }
        if let Some(one) = s.get("oneOf").and_then(Value::as_array) {
            let n = one.iter().filter(|sub| self.conforms(sub, value)).count();
            if n != 1 {
                self.fail(path, format!("{value} matches {n} `oneOf` branches, not 1"));
            }
        }
        if let Some(any) = s.get("anyOf").and_then(Value::as_array)
            && !any.iter().any(|sub| self.conforms(sub, value))
        {
            self.fail(path, format!("{value} matches no `anyOf` branch"));
        }
        if let Some(c) = s.get("const")
            && c != value
        {
            self.fail(path, format!("{value} is not the constant {c}"));
        }
        if let Some(e) = s.get("enum").and_then(Value::as_array)
            && !e.contains(value)
        {
            self.fail(path, format!("{value} is not in the closed set"));
        }

        let closed = s.contains_key("const")
            || s.contains_key("enum")
            || s.contains_key("oneOf")
            || s.contains_key("anyOf")
            || s.contains_key("allOf");
        match s.get("type") {
            Some(Value::String(t)) => self.check_typed(s, t, value, path),
            Some(other) => self.fail(path, format!("unsupported `type` {other}")),
            None if closed => {}
            None => self.fail(path, "schema has no `type` and accepts anything"),
        }
    }

    fn check_typed(&mut self, s: &Map<String, Value>, ty: &str, value: &Value, path: &str) {
        match (ty, value) {
            ("object", Value::Object(o)) => self.check_object(s, o, path),
            ("string", Value::String(v)) => self.check_string(s, v, path),
            ("integer", Value::Number(n)) => self.check_integer(s, n, path),
            ("boolean", Value::Bool(_)) | ("null", Value::Null) => {}
            _ => self.fail(path, format!("{value} is not of type `{ty}`")),
        }
    }

    fn check_object(&mut self, s: &Map<String, Value>, o: &Map<String, Value>, path: &str) {
        if s.get("additionalProperties") != Some(&Value::Bool(false)) {
            self.fail(
                path,
                "object schema does not set `additionalProperties: false`",
            );
        }
        let empty = Map::new();
        let props = s
            .get("properties")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        if let Some(required) = s.get("required").and_then(Value::as_array) {
            for r in required.iter().filter_map(Value::as_str) {
                if !o.contains_key(r) {
                    self.fail(path, format!("required key `{r}` is missing"));
                }
            }
        }
        let mut keys: Vec<&String> = o.keys().collect();
        keys.sort_unstable();
        for k in keys {
            let sub = if path.is_empty() {
                k.clone()
            } else {
                format!("{path}.{k}")
            };
            match props.get(k) {
                Some(p) => self.check(p, &o[k], &sub),
                None => self.fail(&sub, "key is not named by the schema"),
            }
        }
    }

    fn check_string(&mut self, s: &Map<String, Value>, v: &str, path: &str) {
        if s.contains_key("const") || s.contains_key("enum") {
            // Membership was checked in `check`.
            return;
        }
        let format = s.get("format").and_then(Value::as_str);
        let pattern = s.get("pattern").and_then(Value::as_str);
        let allowed = ALLOWED_FORMATS
            .iter()
            .any(|(f, p)| Some(*f) == format && Some(*p) == pattern);
        if !allowed {
            return self.fail(
                path,
                format!("{v:?} is a free-form string (format {format:?})"),
            );
        }
        let re = Regex::new(pattern.unwrap_or_default()).unwrap();
        if !re.is_match(v) {
            self.fail(path, format!("{v:?} does not match {pattern:?}"));
        }
    }

    fn check_integer(&mut self, s: &Map<String, Value>, n: &serde_json::Number, path: &str) {
        let fits = match s.get("format").and_then(Value::as_str) {
            Some("uint64") => n.is_u64(),
            Some("uint32") => n.as_u64().is_some_and(|x| u32::try_from(x).is_ok()),
            Some("int64") | None => n.is_i64() || n.is_u64(),
            Some(f) => return self.fail(path, format!("unknown integer format `{f}`")),
        };
        if !fits {
            self.fail(path, format!("{n} does not fit the integer format"));
        }
        if let Some(min) = s.get("minimum").and_then(Value::as_f64)
            && n.as_f64().is_none_or(|x| x < min)
        {
            self.fail(path, format!("{n} is below the minimum {min}"));
        }
        if let Some(max) = s.get("maximum").and_then(Value::as_f64)
            && n.as_f64().is_none_or(|x| x > max)
        {
            self.fail(path, format!("{n} is above the maximum {max}"));
        }
    }
}

fn schema() -> Value {
    Report::json_schema().as_value().clone()
}

fn assert_conforms(label: &str, value: &Value) {
    let errors = validate(&schema(), value);
    assert!(
        errors.is_empty(),
        "{label} does not match the report schema:\n{}\n{}",
        errors.join("\n"),
        serde_json::to_string_pretty(value).unwrap()
    );
}

/// A report with every counter set to a distinct non-zero value, the last
/// one saturated at `u64::MAX`.
fn full_report() -> Report {
    let mut counters: BTreeMap<String, u64> = Counter::all()
        .zip(1u64..)
        .map(|(c, n)| (c.name(), n))
        .collect();
    if let Some(last) = Counter::all().last() {
        counters.insert(last.name(), u64::MAX);
    }
    Report::from_counters(InstallId::random(), date!(2026 - 11 - 29), &counters)
}

#[test]
fn an_empty_report_matches_the_schema() {
    let report = Report::empty(InstallId::random(), date!(2026 - 11 - 29));
    assert_conforms("empty report", &report.to_value().unwrap());
}

#[test]
fn a_report_with_every_counter_set_matches_the_schema() {
    let report = full_report();
    let value = report.to_value().unwrap();
    assert_conforms("full report", &value);
    // Every counter really is non-zero, so no field was skipped or left out.
    for c in Counter::all() {
        let n = value[c.group()][c.key()].as_u64().unwrap();
        assert!(n > 0, "{} is zero", c.name());
    }
}

#[test]
fn the_wire_bytes_round_trip_and_match_the_schema() {
    // What the transport sends is the serialised string, not a `Value`.
    let bytes = serde_json::to_vec(&full_report()).unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_conforms("serialised bytes", &value);
}

#[tokio::test]
async fn previewed_sent_and_logged_reports_match_the_schema() {
    let store = Store::open_in_memory().await.unwrap();
    let clock = ManualClock::new(DAY1_MORNING);
    let transport = RecordingTransport::new(false);
    let url = Url::parse("https://telemetry.invalid/report").unwrap();
    let t = Telemetry::open_with(
        store,
        config(Some(&url)),
        EnvOverride::NONE,
        Arc::new(clock.clone()),
        Arc::new(transport.clone()),
    )
    .await
    .unwrap();
    t.set(true).await.unwrap();
    for (c, n) in Counter::all().zip(1u64..) {
        t.increment_by(c, n).await;
    }
    // Custom kinds are counted under `other` and never named.
    t.increment(Counter::session_started(&DriverKind::from(
        "my-secret-agent",
    )))
    .await;
    t.increment(Counter::client_connected(&ClientKind::Unknown(
        "vscode-fork".into(),
    )))
    .await;

    clock.set(datetime!(2026-11-30 08:00 UTC));
    let preview = t.preview().await.unwrap().report;
    assert_conforms("preview", &preview);

    t.tick().await.unwrap();
    let sent = transport.sent();
    assert_eq!(sent.len(), 1);
    assert_conforms("sent body", &sent[0]);
    assert_eq!(sent[0], preview);

    let log = t.log(TelemetryLogParams::default()).await.unwrap();
    assert_eq!(log.items.len(), 1);
    assert_conforms("logged report", &log.items[0].report);

    let text = sent[0].to_string();
    assert!(!text.contains("my-secret-agent") && !text.contains("vscode-fork"));
}

/// The validator itself must reject what it is there to catch, or the tests
/// above prove nothing.
#[test]
fn the_validator_rejects_drift() {
    let schema = schema();
    let good = full_report().to_value().unwrap();
    assert!(validate(&schema, &good).is_empty());

    let mutate = |f: &dyn Fn(&mut Value)| {
        let mut v = good.clone();
        f(&mut v);
        validate(&schema, &v)
    };
    let cases: Vec<(&str, Vec<String>)> = vec![
        ("extra top-level key", mutate(&|v| v["agent"] = json!("x"))),
        (
            "extra nested key (a flattened map)",
            mutate(&|v| v["sessions_started"]["my-agent"] = json!(1)),
        ),
        (
            "missing key",
            mutate(&|v| _ = v["errors"].as_object_mut().unwrap().remove("db_busy")),
        ),
        (
            "string where a count goes",
            mutate(&|v| v["features"]["forks"] = json!("3")),
        ),
        (
            "negative count",
            mutate(&|v| v["clients"]["web"] = json!(-1)),
        ),
        (
            "fractional count",
            mutate(&|v| v["clients"]["web"] = json!(1.5)),
        ),
        (
            "os outside the closed set",
            mutate(&|v| v["os"] = json!("plan9")),
        ),
        (
            "arch outside the closed set",
            mutate(&|v| v["arch"] = json!("mips")),
        ),
        (
            "free text in the version",
            mutate(&|v| v["version"] = json!("1.0.0 /home/me")),
        ),
        (
            "malformed day",
            mutate(&|v| v["day"] = json!("29 November")),
        ),
        (
            "malformed install id",
            mutate(&|v| v["install_id"] = json!("not-a-uuid")),
        ),
        (
            "object where a count goes",
            mutate(&|v| v["errors"]["sync_lost"] = json!({})),
        ),
        (
            "wrong schema version type",
            mutate(&|v| v["schema"] = json!("1")),
        ),
        ("not an object", validate(&schema, &json!([good.clone()]))),
    ];
    for (label, errors) in cases {
        assert!(!errors.is_empty(), "the validator accepted: {label}");
    }

    // An open string in the schema is rejected even if the value is benign.
    let open = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": { "name": { "type": "string" } }
    });
    assert!(!validate(&open, &json!({ "name": "linux" })).is_empty());
    // So is a keyword the validator does not know.
    let unknown = json!({ "type": "object", "additionalProperties": false, "propertyNames": {} });
    assert!(!validate(&unknown, &json!({})).is_empty());
}
