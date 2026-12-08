//! The `[projects]` table: how this server makes projects and keeps their
//! checkouts current (docs/machines-and-git.md section 4).
//!
//! ```toml
//! [projects]
//! dir = "~/code"      # where `project/create` makes new projects
//! gh = "gh"           # the GitHub CLI: a name looked up on PATH, or a path
//! fetch = true        # fetch (and fast-forward) before a session starts
//! ```
//!
//! Every key is optional; an unknown key is an error naming the file and
//! the key, as in the other tables this crate owns.

use std::path::Path;

use toml::Table;

use super::file::ConfigError;
use super::tables::{invalid, unknown};

/// The table's name.
pub(super) const PROJECTS_TABLE: &str = "projects";
const KEYS: &[&str] = &["dir", "gh", "fetch"];

/// `[projects]`, with its defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectsSettings {
    /// The directory new projects are made in: absolute, or beginning with
    /// `~/` (the server's user's home). Default `~/code`.
    pub dir: String,
    /// The `gh` program: a name looked up on `PATH`, or a path. Default
    /// `gh`.
    pub gh: String,
    /// Fetch `origin` (and fast-forward a clean checkout that is only
    /// behind) before a session starts. Default true.
    pub fetch: bool,
}

impl Default for ProjectsSettings {
    fn default() -> Self {
        Self {
            dir: "~/code".to_owned(),
            gh: "gh".to_owned(),
            fetch: true,
        }
    }
}

/// Checks the table for unknown keys.
pub(super) fn check_keys(file: &Path, t: &Table) -> Result<(), ConfigError> {
    if let Some(p) = t.get(PROJECTS_TABLE) {
        let p = p
            .as_table()
            .ok_or_else(|| invalid(file, PROJECTS_TABLE, "must be a table"))?;
        for k in p.keys() {
            if !KEYS.contains(&k.as_str()) {
                return Err(unknown(file, format!("{PROJECTS_TABLE}.{k}")));
            }
        }
    }
    Ok(())
}

/// Reads `[projects]` from the file's top-level table.
pub(super) fn read(file: &Path, t: &Table) -> Result<ProjectsSettings, ConfigError> {
    let mut s = ProjectsSettings::default();
    let Some(p) = t.get(PROJECTS_TABLE).and_then(toml::Value::as_table) else {
        return Ok(s);
    };
    for (k, v) in p {
        let key = format!("{PROJECTS_TABLE}.{k}");
        match k.as_str() {
            "dir" => {
                let d = v
                    .as_str()
                    .ok_or_else(|| invalid(file, &key, "must be a string"))?;
                if !(d.starts_with('/') || d == "~" || d.starts_with("~/")) {
                    return Err(invalid(
                        file,
                        &key,
                        "must be an absolute path or begin with `~/`",
                    ));
                }
                s.dir = d.to_owned();
            }
            "gh" => {
                let g = v
                    .as_str()
                    .filter(|g| !g.trim().is_empty())
                    .ok_or_else(|| invalid(file, &key, "must be a program name or a path"))?;
                s.gh = g.to_owned();
            }
            "fetch" => {
                s.fetch = v
                    .as_bool()
                    .ok_or_else(|| invalid(file, &key, "must be true or false"))?;
            }
            _ => return Err(unknown(file, key)),
        }
    }
    Ok(s)
}
