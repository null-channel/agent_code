//! The agent settings an ACP agent entry takes (`[agents.<id>]` in
//! `config.toml`, passed through as `OpenParams::agent_settings`).

use std::collections::BTreeMap;
use std::time::Duration;

use ac_protocol::driver::DriverError;
use ac_protocol::model::PermissionMode;
use serde::Deserialize;
use serde_json::{Map, Value};

/// Parsed settings for one ACP agent.
#[derive(Debug, Clone, PartialEq)]
pub struct AcpSettings {
    /// The program and its arguments. Required.
    pub command: Vec<String>,
    /// Extra environment variables for the agent process.
    pub env: BTreeMap<String, String>,
    /// The `authenticate` method id to use when the agent asks for
    /// authentication. When absent, the first method of type `agent` (the
    /// agent signs in by itself, with no secret from us) is used.
    pub auth_method: Option<String>,
    /// Which ACP mode id (or `mode` config option value) enforces each of our
    /// permission modes. When absent, a small built-in table of common mode
    /// ids is used (see the README).
    pub permission_modes: Option<Vec<(PermissionMode, String)>>,
    /// Apply an agent file's body by replacing the agent's system prompt
    /// instead of appending to it, when the agent supports both.
    pub replace_system_prompt: bool,
    /// How long `initialize`, `authenticate` and session setup may take.
    pub startup_timeout: Duration,
    /// How long other calls to the agent (config changes) may take.
    pub request_timeout: Duration,
    /// How long to wait for the agent to end a cancelled turn before the
    /// driver ends it itself.
    pub cancel_grace: Duration,
}

impl Default for AcpSettings {
    fn default() -> Self {
        Self {
            command: Vec::new(),
            env: BTreeMap::new(),
            auth_method: None,
            permission_modes: None,
            replace_system_prompt: false,
            startup_timeout: Duration::from_secs(60),
            request_timeout: Duration::from_secs(30),
            cancel_grace: Duration::from_secs(10),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CommandWire {
    List(Vec<String>),
    Line(String),
}

#[derive(Deserialize)]
struct Wire {
    #[serde(default)]
    command: Option<CommandWire>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    auth_method: Option<String>,
    #[serde(default)]
    permission_modes: Option<BTreeMap<String, String>>,
    #[serde(default)]
    system_prompt: Option<String>,
    #[serde(default)]
    startup_timeout_secs: Option<f64>,
    #[serde(default)]
    request_timeout_secs: Option<f64>,
    #[serde(default)]
    cancel_grace_secs: Option<f64>,
}

fn invalid(message: impl Into<String>) -> DriverError {
    DriverError::InvalidParams {
        message: message.into(),
    }
}

fn secs(v: Option<f64>, default: Duration, name: &str) -> Result<Duration, DriverError> {
    match v {
        None => Ok(default),
        Some(s) if s.is_finite() && s > 0.0 => Ok(Duration::from_secs_f64(s)),
        Some(_) => Err(invalid(format!("`{name}` must be a positive number"))),
    }
}

impl AcpSettings {
    /// Reads the settings map. Unknown keys are ignored. Errors with
    /// `invalid_params` when `command` is missing or a value has the wrong
    /// type.
    pub fn from_map(map: &Map<String, Value>) -> Result<Self, DriverError> {
        let wire: Wire = serde_json::from_value(Value::Object(map.clone()))
            .map_err(|e| invalid(format!("bad ACP agent settings: {e}")))?;
        let command = match wire.command {
            Some(CommandWire::List(v)) => v,
            Some(CommandWire::Line(s)) => s.split_whitespace().map(str::to_owned).collect(),
            None => Vec::new(),
        };
        if command.first().is_none_or(|c| c.is_empty()) {
            return Err(invalid(
                "an ACP agent needs `command`, for example command = [\"my-agent\", \"--acp\"]",
            ));
        }
        let permission_modes = match wire.permission_modes {
            None => None,
            Some(table) => {
                let mut out = Vec::new();
                for (mode, acp) in table {
                    let parsed = PermissionMode::parse(&mode);
                    if !parsed.is_known() {
                        return Err(invalid(format!("unknown permission mode `{mode}`")));
                    }
                    out.push((parsed, acp));
                }
                Some(out)
            }
        };
        let replace_system_prompt = match wire.system_prompt.as_deref() {
            None | Some("append") => false,
            Some("replace") => true,
            Some(other) => {
                return Err(invalid(format!(
                    "`system_prompt` is `append` or `replace`, not `{other}`"
                )));
            }
        };
        let d = Self::default();
        Ok(Self {
            command,
            env: wire.env,
            auth_method: wire.auth_method,
            permission_modes,
            replace_system_prompt,
            startup_timeout: secs(
                wire.startup_timeout_secs,
                d.startup_timeout,
                "startup_timeout_secs",
            )?,
            request_timeout: secs(
                wire.request_timeout_secs,
                d.request_timeout,
                "request_timeout_secs",
            )?,
            cancel_grace: secs(wire.cancel_grace_secs, d.cancel_grace, "cancel_grace_secs")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn reads_a_full_entry() {
        let s = AcpSettings::from_map(&map(json!({
            "driver": "acp",
            "command": ["gemini", "--acp"],
            "env": {"A": "1"},
            "auth_method": "oauth",
            "permission_modes": {"ask": "default", "plan": "plan"},
            "system_prompt": "replace",
            "cancel_grace_secs": 0.5,
        })))
        .unwrap();
        assert_eq!(s.command, vec!["gemini", "--acp"]);
        assert_eq!(s.env.get("A").map(String::as_str), Some("1"));
        assert_eq!(s.auth_method.as_deref(), Some("oauth"));
        assert_eq!(
            s.permission_modes,
            Some(vec![
                (PermissionMode::Ask, "default".to_owned()),
                (PermissionMode::Plan, "plan".to_owned())
            ])
        );
        assert!(s.replace_system_prompt);
        assert_eq!(s.cancel_grace, Duration::from_millis(500));
    }

    #[test]
    fn a_command_line_is_split_on_whitespace() {
        let s = AcpSettings::from_map(&map(json!({"command": "python -m agent"}))).unwrap();
        assert_eq!(s.command, vec!["python", "-m", "agent"]);
    }

    #[test]
    fn refuses_missing_command_and_bad_values() {
        assert!(AcpSettings::from_map(&map(json!({}))).is_err());
        assert!(AcpSettings::from_map(&map(json!({"command": []}))).is_err());
        assert!(
            AcpSettings::from_map(&map(
                json!({"command": ["a"], "permission_modes": {"yolo": "x"}})
            ))
            .is_err()
        );
        assert!(
            AcpSettings::from_map(&map(json!({"command": ["a"], "request_timeout_secs": -1})))
                .is_err()
        );
    }
}
