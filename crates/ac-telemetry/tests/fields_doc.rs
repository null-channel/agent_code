//! `telemetry-fields.md` must match the report struct's doc comments.
//! Regenerate with `AC_TELEMETRY_BLESS=1 cargo test -p ac-telemetry --test fields_doc`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

#[test]
fn fields_doc_is_current() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("telemetry-fields.md");
    let generated = ac_telemetry::fields_markdown();
    if std::env::var_os("AC_TELEMETRY_BLESS").is_some() {
        std::fs::write(&path, &generated).unwrap();
        return;
    }
    let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        on_disk == generated,
        "{} is stale; run `AC_TELEMETRY_BLESS=1 cargo test -p ac-telemetry --test fields_doc`",
        path.display()
    );
}

#[test]
fn every_report_field_is_listed_with_a_meaning() {
    let md = ac_telemetry::fields_markdown();
    let report = ac_telemetry::Report::empty(ac_telemetry::InstallId::random(), time::Date::MIN);
    let value = serde_json::to_value(&report).unwrap();
    let mut paths = Vec::new();
    for (k, v) in value.as_object().unwrap() {
        paths.push(k.clone());
        if let Some(o) = v.as_object() {
            paths.extend(o.keys().map(|c| format!("{k}.{c}")));
        }
    }
    for p in paths {
        let line = md
            .lines()
            .find(|l| l.starts_with(&format!("| `{p}` |")))
            .unwrap_or_else(|| panic!("{p} missing from the field list"));
        let meaning = line.rsplit('|').nth(1).unwrap().trim();
        assert!(!meaning.is_empty(), "{p} has no meaning");
    }
}
