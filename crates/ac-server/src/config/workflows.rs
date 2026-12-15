#![doc = include_str!("../../WORKFLOWS.md")]

use std::collections::BTreeMap;
use std::path::Path;

use ac_protocol::events::{event_info, names};
use serde::Deserialize;
use serde_json::Value;

use super::ConfigError;
use super::tables::invalid;

/// Which successful pushes archive the session. A pull request's internal
/// push is only an intermediate step, never a completed push command.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveAfterPush {
    /// Only an explicit push that also made a commit.
    #[default]
    CommitAndPush,
    /// Any explicit push that sent work.
    Manual,
    /// Explicit pushes and pushes after a turn that sent work.
    All,
    /// Leave archiving to the user and normal maintenance.
    Never,
}

/// The user's `[workflows]` table. Project configuration cannot supply it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Workflows {
    /// Built-in archive rule, applied in the push event's transaction.
    pub archive_after_push: ArchiveAfterPush,
    /// Local programs that receive matching live events.
    pub(crate) hooks: Vec<Hook>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hook {
    pub on: Vec<String>,
    pub command: Vec<String>,
    #[serde(default)]
    pub when: BTreeMap<String, Value>,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
}

fn default_timeout() -> u64 {
    30
}

impl Hook {
    pub fn matches(&self, name: &str) -> bool {
        self.on.iter().any(|s| s == "*" || s == name)
    }

    fn validate(&self) -> Result<(), String> {
        if self.on.is_empty() {
            return Err("on must name at least one event".into());
        }
        for name in &self.on {
            if name != "*" && (name == names::SYNC_LOST || event_info(name).is_none()) {
                return Err(format!("unsupported workflow event `{name}`"));
            }
        }
        if !self
            .command
            .first()
            .is_some_and(|s| Path::new(s).is_absolute())
            || self.command.iter().any(|s| s.contains('\0'))
        {
            return Err(
                "command must start with an absolute executable path and contain no NULs".into(),
            );
        }
        if !(1..=3600).contains(&self.timeout_secs) {
            return Err("timeout_secs must be between 1 and 3600".into());
        }
        for (key, value) in &self.when {
            if !key.starts_with('/')
                || !(value.is_boolean() || value.is_string() || value.is_number())
            {
                return Err(
                    "when requires JSON pointers mapped to strings, numbers or booleans".into(),
                );
            }
        }
        Ok(())
    }
}

pub(super) fn read(file: &Path, table: &toml::Table) -> Result<Workflows, ConfigError> {
    let Some(v) = table.get("workflows") else {
        return Ok(Workflows::default());
    };
    let settings =
        Workflows::deserialize(v.clone()).map_err(|e| invalid(file, "workflows", e.to_string()))?;
    for (i, hook) in settings.hooks.iter().enumerate() {
        hook.validate()
            .map_err(|e| invalid(file, &format!("workflows.hooks[{i}]"), e))?;
    }
    Ok(settings)
}
