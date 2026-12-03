//! The promise of metrics.md section 2.4, enforced: the report's JSON Schema
//! contains no free-form string anywhere.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::collections::BTreeMap;

use ac_telemetry::{InstallId, Report, ReportDay, check_closed_schema};
use schemars::JsonSchema;
use serde::Serialize;

#[test]
fn report_schema_has_no_free_form_strings() {
    let schema = Report::json_schema();
    if let Err(v) = check_closed_schema(schema.as_value()) {
        panic!(
            "the telemetry report schema lets free-form data through:\n{v:#?}\n{}",
            serde_json::to_string_pretty(schema.as_value()).unwrap()
        );
    }
}

fn violations<T: JsonSchema>() -> Vec<String> {
    let schema = schemars::schema_for!(T);
    match check_closed_schema(schema.as_value()) {
        Ok(()) => Vec::new(),
        Err(v) => v.into_iter().map(|v| v.path).collect(),
    }
}

#[derive(Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WithFreeString {
    count: u64,
    agent_name: String,
}

#[derive(Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Nested {
    inner: WithFreeString,
}

#[derive(Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WithOptionalString {
    path: Option<String>,
}

#[derive(Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WithMap {
    by_model: BTreeMap<String, u64>,
}

#[derive(Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WithAnyValue {
    extra: serde_json::Value,
}

#[derive(Serialize, JsonSchema)]
struct OpenObject {
    count: u64,
}

#[derive(Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WithStringList {
    names: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WithFixedFormats {
    id: InstallId,
    day: ReportDay,
    version: ac_telemetry::Version,
    os: ac_telemetry::Os,
}

#[test]
fn catches_a_free_form_string_field() {
    assert_eq!(violations::<WithFreeString>(), ["#/properties/agent_name"]);
}

#[test]
fn catches_a_free_form_string_in_a_nested_struct() {
    assert_eq!(
        violations::<Nested>(),
        ["#/$defs/WithFreeString/properties/agent_name"]
    );
}

#[test]
fn catches_optional_strings_lists_maps_and_open_values() {
    assert!(!violations::<WithOptionalString>().is_empty());
    assert!(!violations::<WithStringList>().is_empty());
    assert!(!violations::<WithMap>().is_empty());
    assert!(!violations::<WithAnyValue>().is_empty());
    assert!(!violations::<OpenObject>().is_empty());
}

#[test]
fn accepts_closed_enums_and_the_three_fixed_formats() {
    assert_eq!(violations::<WithFixedFormats>(), Vec::<String>::new());
}

#[test]
fn a_format_without_its_pattern_is_not_enough() {
    let schema = serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "properties": { "id": { "type": "string", "format": "uuid" } }
    });
    assert!(check_closed_schema(&schema).is_err());
}
