#![doc = include_str!("../../WORKFLOWS.md")]

use std::collections::BTreeMap;
use std::path::Path;

use ac_protocol::events::{event_info, names};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::ConfigError;
pub(crate) use super::deployment::Deployment;
use super::tables::invalid;

/// Which pushes can archive a session once the work reaches origin/main.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveAfterPush {
    /// Only an explicit push that also made a commit.
    #[default]
    CommitAndPush,
    /// Any explicit push that sent work.
    Manual,
    /// Explicit pushes and pushes after a turn that sent work.
    All,
    /// Disable archiving by ordinary pushes and pull requests.
    Never,
}

/// The user's `[workflows]` table. Project configuration cannot supply it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Workflows {
    /// Direct pushes to main apply the rule in the push transaction.
    pub archive_after_push: ArchiveAfterPush,
    /// Local programs that receive matching live events.
    pub(crate) hooks: Vec<Hook>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hook {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ac_protocol::ProjectId>,
    #[serde(default)]
    pub workspace: bool,
    #[serde(default)]
    pub archive: bool,
    /// Manual, reviewed Git operation. Never fall back to archive alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commit_push_archive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployment: Option<Deployment>,
    pub on: Vec<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub next_commands: Vec<Vec<String>>,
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

    pub fn manual(&self) -> bool {
        self.on.len() == 1 && self.on[0] == "manual"
    }

    pub fn exclusive(&self) -> bool {
        self.workspace || self.deployment.is_some() || self.commit_push_archive
    }

    pub fn commands(&self) -> impl Iterator<Item = &Vec<String>> {
        std::iter::once(&self.command)
            .filter(|cmd| !cmd.is_empty())
            .chain(&self.next_commands)
    }

    fn validate(&self) -> Result<(), String> {
        if self.on.is_empty() {
            return Err("on must name at least one event".into());
        }
        for name in &self.on {
            if !self.manual()
                && name != "*"
                && (name == names::SYNC_LOST || event_info(name).is_none())
            {
                return Err(format!("unsupported workflow event `{name}`"));
            }
        }
        if self.manual() && !self.when.is_empty() {
            return Err("manual workflows cannot filter events".into());
        }
        if self.archive
            && !self.manual()
            && !(self.on == [names::TURN_COMPLETED]
                && self.when.get("/data/turn/status").and_then(Value::as_str) == Some("completed"))
        {
            return Err("archive requires a manual action or a successful turn".into());
        }
        if self.workspace && self.project_id.is_none() {
            return Err("choose a project to run in the workspace".into());
        }
        if let Some(deployment) = &self.deployment {
            if !self.manual()
                || self.project_id.is_none()
                || self.workspace
                || self.archive
                || self.commit_push_archive
                || self.commands().next().is_some()
            {
                return Err("deployments require a dedicated manual project button".into());
            }
            deployment.validate()?;
        } else if self.commit_push_archive {
            if !self.manual() || self.archive || self.workspace || self.commands().next().is_some()
            {
                return Err(
                    "commit_push_archive must be the only action on a session button".into(),
                );
            }
        } else if self.command.is_empty() && (!self.archive || !self.next_commands.is_empty()) {
            return Err("a workflow needs a command or an archive action".into());
        }
        for command in self.commands() {
            if !command.first().is_some_and(|s| Path::new(s).is_absolute())
                || command.iter().any(|s| s.contains('\0'))
            {
                return Err(
                    "command must start with an absolute executable path and contain no NULs"
                        .into(),
                );
            }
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

pub(crate) fn read(file: &Path, table: &toml::Table) -> Result<Workflows, ConfigError> {
    let Some(v) = table.get("workflows") else {
        return Ok(Workflows::default());
    };
    let settings =
        Workflows::deserialize(v.clone()).map_err(|e| invalid(file, "workflows", e.to_string()))?;
    validate(&settings).map_err(|e| invalid(file, "workflows", e))?;
    Ok(settings)
}

pub(crate) fn validate(settings: &Workflows) -> Result<(), String> {
    for (i, hook) in settings.hooks.iter().enumerate() {
        hook.validate().map_err(|e| format!("hooks[{i}]: {e}"))?;
    }
    Ok(())
}
