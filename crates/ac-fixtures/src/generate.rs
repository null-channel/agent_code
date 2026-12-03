//! Writing the fixture files, and checking that the committed ones are
//! current.
//!
//! For each scenario: `<name>.jsonl` (the transcript) and
//! `<name>.view.json` (the expected views). `index.json` lists the
//! scenarios. `README.md` is written by hand and left alone.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::canon;
use crate::recorder::FixtureError;
use crate::scenarios::{self, Scenario};
use crate::view::views;

/// The rendered files of one scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// The scenario name.
    pub name: String,
    /// `<name>.jsonl`.
    pub transcript: String,
    /// `<name>.view.json`.
    pub views: String,
}

/// Records one scenario and renders its files.
pub fn render(s: &Scenario) -> Result<Rendered, FixtureError> {
    let t = scenarios::record(s)?;
    Ok(Rendered {
        name: s.name.to_owned(),
        transcript: t.to_jsonl(),
        views: views(&t).to_json(),
    })
}

/// Records every scenario, in parallel (each on its own runtime).
pub fn render_all() -> Result<Vec<Rendered>, FixtureError> {
    let all = scenarios::all();
    std::thread::scope(|scope| {
        let handles: Vec<_> = all.iter().map(|s| scope.spawn(move || render(s))).collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .map_err(|_| FixtureError::Unexpected("a recording thread panicked".into()))?
            })
            .collect()
    })
}

/// `index.json`: every scenario with its files and header facts.
pub fn index(all: &[Scenario]) -> String {
    let list: Vec<Value> = all
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "description": s.description,
                "script": s.script,
                "scripts": s.scripts,
                "transcript": format!("{}.jsonl", s.name),
                "views": format!("{}.view.json", s.name),
            })
        })
        .collect();
    canon::pretty(&json!({"format": crate::FORMAT_VERSION, "scenarios": list}))
}

/// Every generated file: relative name and content.
pub fn files() -> Result<Vec<(String, String)>, FixtureError> {
    let mut out = vec![("index.json".to_owned(), index(&scenarios::all()))];
    for r in render_all()? {
        out.push((format!("{}.jsonl", r.name), r.transcript));
        out.push((format!("{}.view.json", r.name), r.views));
    }
    Ok(out)
}

fn is_generated(name: &str) -> bool {
    name == "index.json" || name.ends_with(".jsonl") || name.ends_with(".view.json")
}

fn generated_in(dir: &Path) -> Result<BTreeSet<String>, FixtureError> {
    let mut names = BTreeSet::new();
    if dir.exists() {
        for e in std::fs::read_dir(dir)? {
            let name = e?.file_name().to_string_lossy().into_owned();
            if is_generated(&name) {
                names.insert(name);
            }
        }
    }
    Ok(names)
}

/// Writes every file into `dir`, removing generated files of scenarios
/// that no longer exist. Returns the names written.
pub fn write_all(dir: &Path) -> Result<Vec<String>, FixtureError> {
    std::fs::create_dir_all(dir)?;
    let files = files()?;
    let keep: BTreeSet<String> = files.iter().map(|(n, _)| n.clone()).collect();
    for stale in generated_in(dir)?.difference(&keep) {
        std::fs::remove_file(dir.join(stale))?;
    }
    for (name, content) in &files {
        let path: PathBuf = dir.join(name);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(content.as_str()) {
            std::fs::write(&path, content)?;
        }
    }
    Ok(files.into_iter().map(|(n, _)| n).collect())
}

/// Compares `dir` with freshly generated files; returns what differs
/// (empty when everything is current).
pub fn check_dir(dir: &Path) -> Result<Vec<String>, FixtureError> {
    let files = files()?;
    let mut problems = Vec::new();
    let keep: BTreeSet<String> = files.iter().map(|(n, _)| n.clone()).collect();
    for stale in generated_in(dir)?.difference(&keep) {
        problems.push(format!("{stale}: no scenario generates it"));
    }
    for (name, content) in &files {
        match std::fs::read_to_string(dir.join(name)) {
            Ok(old) if old == *content => {}
            Ok(old) => problems.push(format!(
                "{name}: out of date ({})",
                first_difference(&old, content)
            )),
            Err(_) => problems.push(format!("{name}: missing")),
        }
    }
    Ok(problems)
}

fn first_difference(old: &str, new: &str) -> String {
    for (i, (a, b)) in old.lines().zip(new.lines()).enumerate() {
        if a != b {
            return format!("first difference at line {}", i + 1);
        }
    }
    format!(
        "{} lines committed, {} generated",
        old.lines().count(),
        new.lines().count()
    )
}

/// The repository's `fixtures/` directory (from this crate's location).
pub fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// The repository's `schema/` directory.
pub fn schema_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema")
}
