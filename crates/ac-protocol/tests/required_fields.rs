//! Protocol rule: any field added to an existing type within protocol
//! version 1 must be an `Option` (optional in the schema), so an older writer
//! that leaves it out still produces valid messages.
//!
//! This test snapshots, per type, the set of properties the schema marks
//! required, in `tests/snapshots/required_fields.json`, and fails when a type
//! gains or loses a required property, or when a type is added or removed.
//! When you add a new type, update the snapshot deliberately:
//!
//! ```text
//! AC_PROTOCOL_BLESS=1 cargo test -p ac-protocol --test required_fields
//! ```
//!
//! and check in the diff. Never bless a new required field on an existing
//! type: make the field an `Option` instead.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn snapshot_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/required_fields.json")
}

fn current() -> BTreeMap<String, BTreeSet<String>> {
    common::defs()
        .iter()
        .map(|(name, s)| (name.clone(), common::required_of(s)))
        .collect()
}

#[test]
fn required_fields_match_the_snapshot() {
    let now = current();
    let path = snapshot_path();
    if std::env::var_os("AC_PROTOCOL_BLESS").is_some() {
        let mut text = serde_json::to_string_pretty(&now).unwrap();
        text.push('\n');
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it (see the file header)", path.display()));
    let snap: BTreeMap<String, BTreeSet<String>> = serde_json::from_str(&text).unwrap();
    let mut problems = Vec::new();
    for (name, req) in &now {
        match snap.get(name) {
            None => problems.push(format!(
                "new type `{name}`: add it to the snapshot deliberately (AC_PROTOCOL_BLESS=1)"
            )),
            Some(old) => {
                for added in req.difference(old) {
                    problems.push(format!(
                        "`{name}` gained required field `{added}`: fields added within \
                         protocol version 1 must be `Option`"
                    ));
                }
                for removed in old.difference(req) {
                    problems.push(format!(
                        "`{name}` no longer requires `{removed}`: older readers still \
                         expect it"
                    ));
                }
            }
        }
    }
    for name in snap.keys().filter(|n| !now.contains_key(*n)) {
        problems.push(format!("type `{name}` was removed from the protocol"));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
