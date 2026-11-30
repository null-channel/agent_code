//! Generated schema and TypeScript: deterministic, committed, documented.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::PathBuf;

use ac_protocol::codegen::{protocol_schema, schema_files, typescript_files};
use serde_json::Value;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn generation_is_deterministic() {
    assert_eq!(schema_files(), schema_files());
    assert_eq!(typescript_files(), typescript_files());
}

#[test]
fn committed_files_are_current() {
    let root = repo();
    for (dir, files) in [
        (root.join("schema"), schema_files()),
        (
            root.join("packages/protocol/src/generated"),
            typescript_files(),
        ),
    ] {
        for f in files {
            let path = dir.join(f.path);
            let committed = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(
                committed == f.contents,
                "{} is stale; run `just gen`",
                path.display()
            );
        }
    }
}

#[test]
fn definition_names_are_unique_type_names() {
    // schemars appends a digit when two types share a name.
    for name in common::defs().keys() {
        assert!(
            !name.ends_with(|c: char| c.is_ascii_digit()),
            "suspicious definition name {name}"
        );
    }
}

fn check_docs(path: &str, s: &Value, missing: &mut Vec<String>) {
    let Some(props) = s.get("properties").and_then(Value::as_object) else {
        return;
    };
    for (k, p) in props {
        // Union tags and adjacently tagged content are documented by the
        // variant itself.
        let is_tag = p.get("const").is_some();
        let is_content = k == "data"
            && s.get("required")
                .is_some_and(|r| r.as_array().is_some_and(|a| a.len() == 2));
        if p.get("description").is_none() && !is_tag && !is_content {
            missing.push(format!("{path}.{k}"));
        }
    }
}

#[test]
fn every_type_and_field_is_documented() {
    let mut missing = Vec::new();
    for (name, s) in common::defs() {
        if s.get("description").is_none() {
            missing.push(name.clone());
        }
        check_docs(&name, &s, &mut missing);
    }
    assert!(missing.is_empty(), "undocumented: {missing:?}");
}

#[test]
fn no_required_field_is_nullable() {
    // None is omitted on output, so an Option field must not be required.
    // The one exception is JSON-RPC's `id`, which must be present.
    fn nullable(p: &Value) -> bool {
        p.get("type")
            .and_then(Value::as_array)
            .is_some_and(|t| t.iter().any(|x| x == "null"))
            || p.get("anyOf").and_then(Value::as_array).is_some_and(|a| {
                a.iter()
                    .any(|x| x.get("type") == Some(&Value::from("null")))
            })
    }
    for (name, s) in common::defs() {
        let Some(props) = s.get("properties").and_then(Value::as_object) else {
            continue;
        };
        let required: Vec<&str> = s
            .get("required")
            .and_then(Value::as_array)
            .map(|r| r.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        for (k, p) in props {
            if required.contains(&k.as_str()) && nullable(p) {
                assert_eq!((name.as_str(), k.as_str()), ("RpcResponse", "id"));
            }
        }
    }
}

#[test]
fn schema_has_version_and_open_markers() {
    let s = protocol_schema();
    assert_eq!(s["x-protocol-version"], 1);
    let defs = &s["$defs"];
    assert_eq!(defs["ToolKind"]["x-open-enum"], true);
    assert_eq!(defs["ItemBody"]["x-open-union"], "kind");
    assert_eq!(defs["SessionId"]["x-id-prefix"], "ses_");
    let ts = typescript_files();
    let types = &ts.iter().find(|f| f.path == "types.ts").unwrap().contents;
    assert!(types.contains("export type SessionId = `ses_${string}`;"));
    assert!(types.contains("| (string & {});") || types.contains("| (string & {})"));
}

#[test]
fn defaulted_fields_are_optional_only_in_method_params() {
    let defs = common::defs();
    let required = |name: &str| common::required_of(&defs[name]);
    // Params: a caller may leave out every defaulted field.
    assert!(!required("InitializeParams").contains("capabilities"));
    assert!(required("InitializeParams").contains("client"));
    assert!(required("SessionListParams").is_empty());
    assert!(!required("DriverOpenParams").contains("config"));
    assert!(!required("DriverProbeParams").contains("agent_settings"));
    // Everywhere else the writer always writes non-`Option` fields.
    assert!(required("Session").contains("archived"));
    assert!(required("Capabilities").contains("commands"));
    assert!(required("SessionReplay").contains("in_flight"));
    let ts = typescript_files();
    let types = &ts.iter().find(|f| f.path == "types.ts").unwrap().contents;
    assert!(types.contains("  capabilities?: ClientCapabilities;"));
    assert!(types.contains("  include_archived?: boolean;"));
}

#[test]
fn constants_list_every_open_union() {
    let ts = typescript_files();
    let constants = &ts
        .iter()
        .find(|f| f.path == "constants.ts")
        .unwrap()
        .contents;
    for name in [
        "ItemBody",
        "EventPayload",
        "ContentBlock",
        "ToolContent",
        "RequestBody",
        "Resolution",
        "Workspace",
        "McpServer",
        "SessionSubscribeResult",
        "DriverEvent",
    ] {
        assert!(constants.contains(&format!("  {name}: {{ tag: ")), "{name}");
    }
    assert!(
        constants
            .contains(r#"Resolution: { tag: "type", known: ["option", "answers", "declined"] }"#)
    );
}
