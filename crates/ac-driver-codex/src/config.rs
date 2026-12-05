//! Agent settings, permission modes and config options.
//!
//! # Agent settings
//!
//! Read from `agent_settings` (the agent's config entry); all optional:
//!
//! ```toml
//! [agents.codex]
//! driver = "codex"
//! command = "codex"            # or ["/opt/codex/bin/codex", "--flag"]
//! args = ["app-server"]        # what follows the command
//! codex_home = "~/.codex-work" # sets CODEX_HOME for the app-server
//! env = { RUST_LOG = "warn" }  # extra environment
//! request_timeout_secs = 120   # how long to wait for any answer
//! titles = true                # ask for a title for each new session
//! title_model = "gpt-5.4-mini" # the model that makes it (default: the cheapest)
//! title_timeout_secs = 30      # how long a title request may take
//! ```
//!
//! `titles = false` turns off the title request (one extra request per new
//! session, see [`crate::title`]); a name Codex gives the thread by itself
//! is still passed on.
//!
//! # Permission modes
//!
//! Codex enforces these natively through its approval policy and sandbox,
//! which `turn/start` sets per turn (and for later turns):
//!
//! | Mode          | `approvalPolicy` | sandbox              |
//! |---------------|------------------|----------------------|
//! | `ask`         | `untrusted`      | `workspace-write`    |
//! | `plan`        | `never`          | `read-only`          |
//! | `auto`        | `on-request`     | `workspace-write`    |
//! | `full_access` | `never`          | `danger-full-access` |
//!
//! `accept_edits` is not declared: Codex has no setting that allows edits
//! while still asking before every command.

use std::collections::BTreeMap;
use std::time::Duration;

use ac_protocol::model::{
    ConfigChoice, ConfigOption, ConfigOptionKind, ConfigValue, ModelInfo, PermissionMode,
};
use serde_json::{Map, Value, json};

use crate::transport::LaunchSpec;
use crate::wire::client::Model;

/// The driver's settings for one agent.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// How to start the app-server.
    pub launch: LaunchSpec,
    /// How long to wait for any answer from it.
    pub request_timeout: Duration,
    /// Ask for a title for a new session (`titles`, default true).
    pub titles: bool,
    /// The model that makes the title (`title_model`); the cheapest listed
    /// one when absent.
    pub title_model: Option<String>,
    /// How long a title request may take (`title_timeout_secs`).
    pub title_timeout: Duration,
}

/// How long a title request may take by default.
pub const TITLE_TIMEOUT: Duration = Duration::from_secs(30);

impl Settings {
    /// Reads settings, falling back to defaults for anything missing or of
    /// the wrong type.
    pub fn from_map(m: &Map<String, Value>) -> Self {
        let mut program = "codex".to_owned();
        let mut args: Vec<String> = Vec::new();
        match m.get("command") {
            Some(Value::String(s)) if !s.is_empty() => program = s.clone(),
            Some(Value::Array(a)) => {
                let mut parts = a.iter().filter_map(Value::as_str).map(str::to_owned);
                if let Some(p) = parts.next() {
                    program = p;
                    args.extend(parts);
                }
            }
            _ => {}
        }
        match m.get("args").and_then(Value::as_array) {
            Some(a) => args.extend(a.iter().filter_map(Value::as_str).map(str::to_owned)),
            None => args.push("app-server".into()),
        }
        let mut env: BTreeMap<String, String> = m
            .get("env")
            .and_then(Value::as_object)
            .map(|e| {
                e.iter()
                    .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(home) = m.get("codex_home").and_then(Value::as_str) {
            env.insert("CODEX_HOME".into(), home.to_owned());
        }
        let secs = m
            .get("request_timeout_secs")
            .and_then(Value::as_u64)
            .unwrap_or(120)
            .max(1);
        let titles = m.get("titles").and_then(Value::as_bool).unwrap_or(true);
        let title_model = m
            .get("title_model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let title_timeout = m
            .get("title_timeout_secs")
            .and_then(Value::as_f64)
            .filter(|s| s.is_finite() && *s > 0.0)
            .map_or(TITLE_TIMEOUT, |s| Duration::from_secs_f64(s.min(3600.0)));
        Self {
            launch: LaunchSpec {
                program,
                args,
                env,
                cwd: None,
            },
            request_timeout: Duration::from_secs(secs),
            titles,
            title_model,
            title_timeout,
        }
    }
}

/// The permission modes Codex enforces natively.
pub const PERMISSION_MODES: [PermissionMode; 4] = [
    PermissionMode::Ask,
    PermissionMode::Plan,
    PermissionMode::Auto,
    PermissionMode::FullAccess,
];

/// Codex's settings for one permission mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodexPolicy {
    /// `AskForApproval`.
    pub approval: &'static str,
    /// `SandboxMode`, for `thread/start`.
    pub sandbox_mode: &'static str,
}

impl CodexPolicy {
    /// The `SandboxPolicy` object for `turn/start`.
    pub fn sandbox_policy(&self) -> Value {
        match self.sandbox_mode {
            "read-only" => json!({"type": "readOnly"}),
            "danger-full-access" => json!({"type": "dangerFullAccess"}),
            _ => json!({"type": "workspaceWrite"}),
        }
    }
}

/// The Codex settings for a declared mode; `None` for a mode Codex does not
/// enforce.
pub fn policy_for(mode: &PermissionMode) -> Option<CodexPolicy> {
    let (approval, sandbox_mode) = match mode {
        PermissionMode::Ask => ("untrusted", "workspace-write"),
        PermissionMode::Plan => ("never", "read-only"),
        PermissionMode::Auto => ("on-request", "workspace-write"),
        PermissionMode::FullAccess => ("never", "danger-full-access"),
        _ => return None,
    };
    Some(CodexPolicy {
        approval,
        sandbox_mode,
    })
}

/// The mode matching what Codex reports (`approvalPolicy` and the sandbox
/// policy's `type`), when it is one of ours.
pub fn mode_from_codex(
    approval: Option<&Value>,
    sandbox: Option<&Value>,
) -> Option<PermissionMode> {
    let approval = approval?.as_str()?;
    let sandbox = match sandbox?.get("type").and_then(Value::as_str)? {
        "readOnly" => "read-only",
        "workspaceWrite" => "workspace-write",
        "dangerFullAccess" => "danger-full-access",
        _ => return None,
    };
    PERMISSION_MODES.into_iter().find(|m| {
        policy_for(m).is_some_and(|p| p.approval == approval && p.sandbox_mode == sandbox)
    })
}

/// What Codex's own configuration (`config.toml` and its layers) sets for a
/// new thread. A thread started with no model runs on the configured one;
/// the catalog's default (`isDefault`) is only what it runs on when the
/// configuration names none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Configured {
    /// `model`.
    pub model: Option<String>,
    /// `model_reasoning_effort`.
    pub effort: Option<String>,
}

impl Configured {
    /// The model a new thread starts on: the configured one, else the
    /// catalog's default.
    pub fn start_model(&self, models: &[Model]) -> Option<String> {
        self.model.clone().or_else(|| {
            models
                .iter()
                .find(|m| m.is_default)
                .map(|m| m.slug().to_owned())
        })
    }
}

/// The models as the probe reports them (hidden ones left out). The default
/// is the one a new session starts on: `start` when known, else the
/// catalog's.
pub fn model_infos(models: &[Model], start: Option<&str>) -> Vec<ModelInfo> {
    models
        .iter()
        .filter(|m| !m.hidden)
        .map(|m| ModelInfo {
            id: m.slug().to_owned(),
            name: (!m.display_name.is_empty()).then(|| m.display_name.clone()),
            default: match start {
                Some(s) => m.slug() == s || m.id == s,
                None => m.is_default,
            },
            efforts: m
                .supported_reasoning_efforts
                .iter()
                .map(|e| e.reasoning_effort.clone())
                .collect(),
            context_size: None,
        })
        .collect()
}

/// The `model`, `effort` and `permission_mode` options. `model` is the
/// selected model (for the effort choices).
pub fn config_options(models: &[Model], model: Option<&str>) -> Vec<ConfigOption> {
    let visible: Vec<&Model> = models.iter().filter(|m| !m.hidden).collect();
    let mut out = Vec::new();
    if !visible.is_empty() {
        out.push(ConfigOption {
            key: "model".into(),
            label: "Model".into(),
            description: None,
            kind: ConfigOptionKind::Select,
            choices: visible
                .iter()
                .map(|m| ConfigChoice {
                    value: ConfigValue::from(m.slug()),
                    label: if m.display_name.is_empty() {
                        m.slug().to_owned()
                    } else {
                        m.display_name.clone()
                    },
                    description: (!m.description.is_empty()).then(|| m.description.clone()),
                })
                .collect(),
            default: visible
                .iter()
                .find(|m| m.is_default)
                .map(|m| ConfigValue::from(m.slug())),
        });
    }
    let current = model
        .and_then(|id| find_model(models, id))
        .or_else(|| visible.iter().copied().find(|m| m.is_default));
    if let Some(m) = current
        && !m.supported_reasoning_efforts.is_empty()
    {
        out.push(ConfigOption {
            key: "effort".into(),
            label: "Reasoning effort".into(),
            description: None,
            kind: ConfigOptionKind::Select,
            choices: m
                .supported_reasoning_efforts
                .iter()
                .map(|e| ConfigChoice {
                    value: ConfigValue::from(e.reasoning_effort.as_str()),
                    label: e.reasoning_effort.clone(),
                    description: (!e.description.is_empty()).then(|| e.description.clone()),
                })
                .collect(),
            default: m.default_reasoning_effort.as_deref().map(ConfigValue::from),
        });
    }
    out
}

/// The options of an agent no session of which exists yet: those of
/// [`config_options`] for the model a new thread starts on, with the
/// defaults a new thread really gets (the configured model and effort
/// before the catalog's).
pub fn start_options(models: &[Model], configured: &Configured) -> Vec<ConfigOption> {
    let start = configured.start_model(models);
    let mut options = config_options(models, start.as_deref());
    for o in &mut options {
        match o.key.as_str() {
            "model" => {
                if let Some(m) = &start {
                    o.default = Some(ConfigValue::from(m.as_str()));
                }
            }
            "effort" => {
                if let Some(e) = &configured.effort {
                    o.default = Some(ConfigValue::from(e.as_str()));
                }
            }
            _ => {}
        }
    }
    options
}

/// A model by slug or catalog id.
pub fn find_model<'a>(models: &'a [Model], id: &str) -> Option<&'a Model> {
    models.iter().find(|m| m.slug() == id || m.id == id)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_settings() {
        let v = json!({"command": ["/x/codex", "-c", "a=1"], "codex_home": "/h",
                       "request_timeout_secs": 5});
        let s = Settings::from_map(v.as_object().unwrap());
        assert_eq!(s.launch.program, "/x/codex");
        assert_eq!(s.launch.args, vec!["-c", "a=1", "app-server"]);
        assert_eq!(
            s.launch.env.get("CODEX_HOME").map(String::as_str),
            Some("/h")
        );
        assert_eq!(s.request_timeout, Duration::from_secs(5));
        let d = Settings::from_map(&Map::new());
        assert_eq!(d.launch.program, "codex");
        assert_eq!(d.launch.args, vec!["app-server"]);
        assert!(d.titles);
        assert_eq!(d.title_model, None);
        assert_eq!(d.title_timeout, TITLE_TIMEOUT);
    }

    #[test]
    fn reads_title_settings() {
        let v = json!({"titles": false, "title_model": " gpt-x ", "title_timeout_secs": 0.5});
        let s = Settings::from_map(v.as_object().unwrap());
        assert!(!s.titles);
        assert_eq!(s.title_model.as_deref(), Some("gpt-x"));
        assert_eq!(s.title_timeout, Duration::from_millis(500));
        // Wrong types fall back to the defaults, like every other setting.
        let v = json!({"titles": "no", "title_model": 3, "title_timeout_secs": -1});
        let s = Settings::from_map(v.as_object().unwrap());
        assert!(s.titles);
        assert_eq!(s.title_model, None);
        assert_eq!(s.title_timeout, TITLE_TIMEOUT);
    }

    #[test]
    fn modes_round_trip() {
        for m in PERMISSION_MODES {
            let p = policy_for(&m).unwrap();
            let back = mode_from_codex(Some(&json!(p.approval)), Some(&p.sandbox_policy()));
            assert_eq!(back, Some(m));
        }
        assert!(policy_for(&PermissionMode::AcceptEdits).is_none());
    }
}
