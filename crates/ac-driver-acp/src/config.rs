//! The session's configuration as the agent offers it: ACP session config
//! options (`session/set_config_option`) or, for older agents, session modes
//! (`session/set_mode`), mapped to our [`ConfigOption`]s, [`SessionConfig`]
//! and permission modes.
//!
//! Keys: an option of category `model` is `model`, `thought_level` is
//! `effort`, `mode` (or the legacy modes) is `mode`; any other option keeps
//! its ACP id (prefixed `option.` if that id is one of the shared keys).
//! Values of select options are the ACP value ids, as strings.
//!
//! Permission modes: a permission mode is declared only when the agent's
//! mode selector offers a value that enforces it, found through the agent's
//! `permission_modes` setting or the built-in table of common mode ids
//! ([`DEFAULT_PERMISSION_TABLE`]). Setting `permission_mode` selects that
//! mode value.

use std::collections::BTreeMap;

use ac_protocol::driver::DriverError;
use ac_protocol::model::{
    ConfigChoice, ConfigOption, ConfigOptionKind, ConfigValue, PermissionMode, SessionConfig,
};
use agent_client_protocol::v1::schema as acp;

/// Common ACP mode ids, in order of preference, for each permission mode.
pub const DEFAULT_PERMISSION_TABLE: &[(&str, &[&str])] = &[
    ("ask", &["ask", "default"]),
    (
        "accept_edits",
        &["accept_edits", "acceptEdits", "autoEdit", "auto_edit"],
    ),
    ("plan", &["plan"]),
    ("auto", &["auto"]),
    (
        "full_access",
        &["full_access", "fullAccess", "bypassPermissions", "yolo"],
    ),
];

const RESERVED: &[&str] = &["model", "effort", "permission_mode", "mode"];

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum OptValue {
    Select(String),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Choice {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    Model,
    Effort,
    Mode,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AcpOption {
    /// The ACP config option id (or the mode id holder for legacy modes).
    pub id: String,
    pub key: String,
    label: String,
    description: Option<String>,
    pub value: OptValue,
    pub choices: Vec<Choice>,
    category: Category,
    /// Set through `session/set_mode` (no config options offered).
    pub legacy_mode: bool,
}

/// How to apply a `set_config` call.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SetPlan {
    /// `session/set_config_option`.
    Option { config_id: String, value: OptValue },
    /// `session/set_mode`.
    Mode { mode_id: String },
}

/// The configuration the agent offers and its current values.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ConfigModel {
    options: Vec<AcpOption>,
    /// The permission table in effect (from settings or the default).
    table: Vec<(PermissionMode, Vec<String>)>,
}

fn select_choices(options: &acp::SessionConfigSelectOptions) -> Vec<Choice> {
    let conv = |o: &acp::SessionConfigSelectOption| Choice {
        id: o.value.to_string(),
        name: o.name.clone(),
        description: o.description.clone(),
    };
    match options {
        acp::SessionConfigSelectOptions::Ungrouped(v) => v.iter().map(conv).collect(),
        acp::SessionConfigSelectOptions::Grouped(groups) => groups
            .iter()
            .flat_map(|g| g.options.iter().map(conv))
            .collect(),
        _ => Vec::new(),
    }
}

impl ConfigModel {
    /// A model with the permission table from settings, or the default one.
    pub fn new(table: Option<&[(PermissionMode, String)]>) -> Self {
        let table = match table {
            Some(t) => t
                .iter()
                .map(|(m, id)| (m.clone(), vec![id.clone()]))
                .collect(),
            None => DEFAULT_PERMISSION_TABLE
                .iter()
                .map(|(m, ids)| {
                    (
                        PermissionMode::parse(m),
                        ids.iter().map(|s| (*s).to_owned()).collect(),
                    )
                })
                .collect(),
        };
        Self {
            options: Vec::new(),
            table,
        }
    }

    /// Loads what a session setup response offered: config options when
    /// present (they supersede modes), otherwise the legacy modes.
    pub fn load(
        &mut self,
        config_options: Option<&[acp::SessionConfigOption]>,
        modes: Option<&acp::SessionModeState>,
    ) {
        match (config_options, modes) {
            (Some(opts), _) if !opts.is_empty() => self.replace_options(opts),
            (_, Some(modes)) => {
                self.options = vec![AcpOption {
                    id: "mode".into(),
                    key: "mode".into(),
                    label: "Mode".into(),
                    description: None,
                    value: OptValue::Select(modes.current_mode_id.to_string()),
                    choices: modes
                        .available_modes
                        .iter()
                        .map(|m| Choice {
                            id: m.id.to_string(),
                            name: m.name.clone(),
                            description: m.description.clone(),
                        })
                        .collect(),
                    category: Category::Mode,
                    legacy_mode: true,
                }];
            }
            _ => self.options.clear(),
        }
    }

    /// Replaces the config options with the agent's complete new list.
    pub fn replace_options(&mut self, opts: &[acp::SessionConfigOption]) {
        let mut used: Vec<String> = Vec::new();
        let mut out = Vec::new();
        for o in opts {
            let category = match &o.category {
                Some(acp::SessionConfigOptionCategory::Model) => Category::Model,
                Some(acp::SessionConfigOptionCategory::ThoughtLevel) => Category::Effort,
                Some(acp::SessionConfigOptionCategory::Mode) => Category::Mode,
                _ => Category::Other,
            };
            let id = o.id.to_string();
            let wanted = match category {
                Category::Model => "model".to_owned(),
                Category::Effort => "effort".to_owned(),
                Category::Mode => "mode".to_owned(),
                Category::Other => id.clone(),
            };
            let (key, category) = if used.contains(&wanted)
                || (category == Category::Other && RESERVED.contains(&wanted.as_str()))
            {
                (format!("option.{id}"), Category::Other)
            } else {
                (wanted, category)
            };
            let (value, choices) = match &o.kind {
                acp::SessionConfigKind::Select(s) => (
                    OptValue::Select(s.current_value.to_string()),
                    select_choices(&s.options),
                ),
                acp::SessionConfigKind::Boolean(b) => (OptValue::Bool(b.current_value), Vec::new()),
                _ => continue,
            };
            used.push(key.clone());
            out.push(AcpOption {
                id,
                key,
                label: o.name.clone(),
                description: o.description.clone(),
                value,
                choices,
                category,
                legacy_mode: false,
            });
        }
        self.options = out;
    }

    /// The agent switched mode by itself (`current_mode_update`).
    pub fn set_current_mode(&mut self, mode_id: &str) {
        if let Some(o) = self
            .options
            .iter_mut()
            .find(|o| o.category == Category::Mode)
        {
            o.value = OptValue::Select(mode_id.to_owned());
        }
    }

    /// Records a value the agent accepted.
    pub fn set_value(&mut self, plan: &SetPlan) {
        match plan {
            SetPlan::Option { config_id, value } => {
                if let Some(o) = self.options.iter_mut().find(|o| &o.id == config_id) {
                    o.value = value.clone();
                }
            }
            SetPlan::Mode { mode_id } => self.set_current_mode(mode_id),
        }
    }

    fn mode_option(&self) -> Option<&AcpOption> {
        self.options.iter().find(|o| o.category == Category::Mode)
    }

    /// Each permission mode the agent enforces, with the mode value that
    /// enforces it.
    fn permission_map(&self) -> Vec<(PermissionMode, String)> {
        let Some(mode) = self.mode_option() else {
            return Vec::new();
        };
        self.table
            .iter()
            .filter_map(|(perm, ids)| {
                ids.iter()
                    .find(|id| mode.choices.iter().any(|c| &c.id == *id))
                    .map(|id| (perm.clone(), id.clone()))
            })
            .collect()
    }

    /// The permission modes declared in the capabilities.
    pub fn permission_modes(&self) -> Vec<PermissionMode> {
        self.permission_map().into_iter().map(|(m, _)| m).collect()
    }

    /// Our config options.
    pub fn config_options(&self) -> Vec<ConfigOption> {
        self.options
            .iter()
            .map(|o| ConfigOption {
                key: o.key.clone(),
                label: o.label.clone(),
                description: o.description.clone(),
                kind: match o.value {
                    OptValue::Select(_) => ConfigOptionKind::Select,
                    OptValue::Bool(_) => ConfigOptionKind::Boolean,
                },
                choices: o
                    .choices
                    .iter()
                    .map(|c| ConfigChoice {
                        value: ConfigValue::String(c.id.clone()),
                        label: c.name.clone(),
                        description: c.description.clone(),
                    })
                    .collect(),
                default: None,
            })
            .collect()
    }

    /// The configuration in effect.
    pub fn session_config(&self) -> SessionConfig {
        let mut config = SessionConfig::default();
        let mut options = BTreeMap::new();
        for o in &self.options {
            let value = match &o.value {
                OptValue::Select(s) => ConfigValue::String(s.clone()),
                OptValue::Bool(b) => ConfigValue::Bool(*b),
            };
            match (o.category, &o.value) {
                (Category::Model, OptValue::Select(s)) => config.model = Some(s.clone()),
                (Category::Effort, OptValue::Select(s)) => config.effort = Some(s.clone()),
                _ => {
                    options.insert(o.key.clone(), value);
                }
            }
        }
        if let Some(OptValue::Select(current)) = self.mode_option().map(|o| &o.value) {
            config.permission_mode = self
                .permission_map()
                .into_iter()
                .find(|(_, id)| id == current)
                .map(|(m, _)| m);
        }
        config.options = options;
        config
    }

    fn plan_for(option: &AcpOption, value: OptValue) -> SetPlan {
        if option.legacy_mode
            && let OptValue::Select(mode_id) = value
        {
            return SetPlan::Mode { mode_id };
        }
        SetPlan::Option {
            config_id: option.id.clone(),
            value,
        }
    }

    /// Works out how to set `key` to `value`, or why it cannot be set.
    pub fn resolve_set(&self, key: &str, value: &ConfigValue) -> Result<SetPlan, DriverError> {
        let bad = |message: String| DriverError::InvalidParams { message };
        if key == "permission_mode" {
            let Some(s) = value.as_str() else {
                return Err(bad("`permission_mode` takes a string".into()));
            };
            let wanted = PermissionMode::parse(s);
            let Some((_, id)) = self
                .permission_map()
                .into_iter()
                .find(|(m, _)| *m == wanted)
            else {
                return Err(DriverError::Unsupported {
                    capability: "permission_mode".into(),
                });
            };
            let Some(mode) = self.mode_option() else {
                return Err(DriverError::Unsupported {
                    capability: "permission_mode".into(),
                });
            };
            return Ok(Self::plan_for(mode, OptValue::Select(id)));
        }
        let Some(option) = self.options.iter().find(|o| o.key == key) else {
            return Err(DriverError::Unsupported {
                capability: "config".into(),
            });
        };
        let v = match (&option.value, value) {
            (OptValue::Select(_), ConfigValue::String(s)) => {
                if !option.choices.iter().any(|c| &c.id == s) {
                    return Err(bad(format!("`{s}` is not a choice of `{key}`")));
                }
                OptValue::Select(s.clone())
            }
            (OptValue::Bool(_), ConfigValue::Bool(b)) => OptValue::Bool(*b),
            (OptValue::Select(_), _) => return Err(bad(format!("`{key}` takes a string"))),
            (OptValue::Bool(_), _) => return Err(bad(format!("`{key}` takes a boolean"))),
        };
        Ok(Self::plan_for(option, v))
    }

    /// The `set_config` calls that bring the session to `wanted` (from
    /// `OpenParams::config`), skipping values already in effect and values
    /// that cannot be set.
    pub fn initial_plans(&self, wanted: &SessionConfig) -> Vec<SetPlan> {
        let current = self.session_config();
        let mut out = Vec::new();
        let mut push = |key: &str, v: ConfigValue| match self.resolve_set(key, &v) {
            Ok(p) => out.push(p),
            Err(e) => tracing::debug!("initial config `{key}` not applied: {e}"),
        };
        if let Some(m) = &wanted.model
            && current.model.as_ref() != Some(m)
        {
            push("model", ConfigValue::String(m.clone()));
        }
        if let Some(e) = &wanted.effort
            && current.effort.as_ref() != Some(e)
        {
            push("effort", ConfigValue::String(e.clone()));
        }
        if let Some(p) = &wanted.permission_mode
            && current.permission_mode.as_ref() != Some(p)
        {
            push(
                "permission_mode",
                ConfigValue::String(p.as_str().to_owned()),
            );
        }
        for (k, v) in &wanted.options {
            if current.options.get(k) != Some(v) {
                push(k, v.clone());
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
