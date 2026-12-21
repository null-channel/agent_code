//! Agent definitions and the per-session settings the native driver takes.
//!
//! # `agent_settings` (in `OpenParams` and `DriverProbeParams`)
//!
//! A JSON object; every member is optional, and an unknown member is an
//! `invalid_params` error naming it, so a typo never passes silently.
//!
//! ```json
//! {
//!   "model": "anthropic/claude-opus-5-5",
//!   "effort": "high",
//!   "permission_mode": "ask",
//!   "permissions":         [{"action": "execute", "resource": "git diff*", "effect": "allow"}],
//!   "user_permissions":    [{"action": "fetch",   "resource": "*",         "effect": "deny"}],
//!   "project_permissions": [{"action": "edit",    "resource": "secrets/**", "effect": "deny"}],
//!   "mcp": ["github"],
//!   "subagents": ["reviewer"],
//!   "titles": true,
//!   "title_model": "anthropic/claude-haiku-4-5",
//!   "limits": {
//!     "max_model_calls": 100,
//!     "max_output_tokens": 32000,
//!     "context_tokens": 150000,
//!     "keep_recent_turns": 2,
//!     "subagent_depth": 1
//!   }
//! }
//! ```
//!
//! - `model` (`provider/model`), `effort` (`low` to `max`) and
//!   `permission_mode` (`ask`, `accept_edits`, `plan`, `full_access`) are the
//!   defaults; `OpenParams.config` overrides each when set.
//! - `provider` restricts model discovery and requests to one configured
//!   provider. Scoped sessions have no subagents, images or effort setting.
//! - `instructions` supplies a system prompt when the server has not provided
//!   one separately.
//! - `permissions` are the agent file's rules; `user_permissions` and
//!   `project_permissions` the rules from the user's and the project's
//!   config (`[permissions] rules`). The server sets both for every
//!   session on a rule-enforcing driver, replacing whatever an agent file
//!   says, and the project's only while the project is trusted. See
//!   [`crate::rules`] for how they combine.
//! - `tools` is the built-in tool allowlist for provider-scoped agents.
//!   Omit it to allow all built-ins, or use an empty list to turn them off.
//!   MCP tools are configured separately.
//! - `mcp` names which of the MCP servers passed in `OpenParams.mcp_servers`
//!   this agent uses. Absent: all of them. A name that was not passed is an
//!   error.
//! - `subagents` names which agent definitions (those marked `subagent` or
//!   `all`) the `task` tool may run. Absent: every such definition.
//! - `mode` (`primary`, `subagent`, `all`) is the agent file's own key; it
//!   is accepted and otherwise ignored here.
//! - `titles` (default `true`): when a new session's first turn starts
//!   (and the session was not opened with a title), the driver asks the
//!   model, in a small request of its own beside the turn, for a title, and
//!   sends it as `session_title` with that request's usage. `false` turns
//!   the request off. See [`crate::title`].
//! - `title_model` (`provider/model`): the model that request uses. Absent:
//!   the session's own model. A model no configured provider serves is not
//!   an error: the request fails quietly (logged) and the session keeps the
//!   title the server took from the first prompt.
//! - `limits`: `max_model_calls` per turn (the turn then ends with
//!   `max_turns`), `max_output_tokens` per model request, `context_tokens`
//!   (the context budget; default 90% of the model's context window less the
//!   output reserve), `keep_recent_turns` kept verbatim by compaction, and
//!   `subagent_depth` (how deep subagents may nest; 0 turns the `task` tool
//!   off).

use ac_llm::{LlmError, ModelId, Registry, Resolved};
use ac_protocol::model::PermissionMode;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::rules::Rule;

/// Whether an agent definition is offered to people, to the `task` tool, or
/// both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    /// Started by people only.
    #[default]
    Primary,
    /// Run only by another agent's `task` tool.
    Subagent,
    /// Both.
    All,
}

impl AgentMode {
    /// True when the `task` tool may run it.
    pub fn is_subagent(self) -> bool {
        matches!(self, Self::Subagent | Self::All)
    }
}

/// A native agent definition: an agent file's frontmatter and body. The
/// command-line program reads agent files and passes the definitions to
/// [`crate::NativeDriver::new`]; definitions marked `subagent` (or `all`) are
/// what the `task` tool can run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentDefinition {
    /// The agent id (the file name without `.md`).
    pub id: String,
    /// One sentence about what it does; shown to the model in the `task`
    /// tool's description.
    #[serde(default)]
    pub description: Option<String>,
    /// `provider/model`. Absent: the calling session's model.
    #[serde(default)]
    pub model: Option<String>,
    /// Reasoning effort. Absent: the calling session's effort.
    #[serde(default)]
    pub effort: Option<String>,
    /// Who may start it.
    #[serde(default)]
    pub mode: AgentMode,
    /// The permission mode it asks for. A subagent never gets a looser mode
    /// than the session that runs it: the stricter of the two applies.
    #[serde(default)]
    pub permission_mode: Option<PermissionMode>,
    /// The agent file's permission rules.
    #[serde(default)]
    pub permissions: Vec<Rule>,
    /// MCP servers it uses, by name, from the session's servers. Absent: all.
    #[serde(default)]
    pub mcp: Option<Vec<String>>,
    /// The file's body: the agent's system prompt.
    #[serde(default)]
    pub prompt: String,
}

/// Limits for a session. See the module documentation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// Most model requests in one turn (subagent requests excluded).
    pub max_model_calls: u32,
    /// Output limit per model request. Absent: the model's own limit from
    /// ac-llm, capped at 64 000.
    pub max_output_tokens: Option<u32>,
    /// The context budget in tokens. Absent: derived from the model's
    /// context window.
    pub context_tokens: Option<u64>,
    /// Turns compaction keeps verbatim.
    pub keep_recent_turns: usize,
    /// How deep subagents may nest. 0 turns the `task` tool off.
    pub subagent_depth: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_model_calls: 100,
            max_output_tokens: None,
            context_tokens: None,
            keep_recent_turns: 2,
            subagent_depth: 1,
        }
    }
}

/// The native driver's `agent_settings`. See the module documentation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct NativeSettings {
    /// Default model, `provider/model`.
    pub model: Option<String>,
    /// The only configured provider this agent may use, when set.
    pub provider: Option<String>,
    /// Agent instructions when the server does not pass a system prompt.
    pub instructions: Option<String>,
    /// Default effort.
    pub effort: Option<String>,
    /// Default permission mode.
    pub permission_mode: Option<PermissionMode>,
    /// The agent's rules.
    pub permissions: Vec<Rule>,
    /// The user config's rules.
    pub user_permissions: Vec<Rule>,
    /// The project config's rules.
    pub project_permissions: Vec<Rule>,
    /// Built-in tool names to use. Absent: all built-in tools.
    pub tools: Option<Vec<String>>,
    /// MCP server names to use. Absent: all passed.
    pub mcp: Option<Vec<String>>,
    /// Subagent ids the `task` tool may run. Absent: all.
    pub subagents: Option<Vec<String>>,
    /// Whether a new session asks the model for a title. Absent: yes.
    pub titles: Option<bool>,
    /// The model the title request uses, `provider/model`. Absent: the
    /// session's own model.
    pub title_model: Option<String>,
    /// Limits.
    pub limits: Limits,
    /// The agent file's `mode` (who may start it). Accepted so an agent
    /// file usable as a subagent opens as a session too; the definitions
    /// passed to [`crate::NativeDriver::new`] are what decide who runs it.
    pub mode: Option<AgentMode>,
}

impl NativeSettings {
    /// Parses `agent_settings`, rejecting unknown members and bad values with
    /// a message that names them.
    pub fn parse(map: &Map<String, Value>) -> Result<Self, String> {
        let s: Self = serde_json::from_value(Value::Object(map.clone()))
            .map_err(|e| format!("invalid native agent settings: {e}"))?;
        if let Some(provider) = &s.provider {
            if provider.trim().is_empty() || provider.trim() != provider || provider.contains('/') {
                return Err("`provider` must name a configured provider".to_owned());
            }
            if let Some(model) = &s.model {
                s.check_model_scope(model)
                    .map_err(|e| format!("`model`: {e}"))?;
            }
        }
        if let Some(tools) = &s.tools {
            if s.provider.is_none() {
                return Err("`tools` requires a provider-scoped agent".to_owned());
            }
            let available = crate::builtin_tool_names();
            if let Some(name) = tools.iter().find(|name| !available.contains(name)) {
                return Err(format!("`{name}` is not a selectable built-in tool"));
            }
        }
        if let Some(e) = &s.effort {
            crate::config::parse_effort(e)?;
        }
        if let Some(m) = &s.permission_mode {
            crate::config::check_mode(m)?;
        }
        if let Some(m) = &s.title_model {
            s.check_model_scope(m)
                .map_err(|e| format!("`title_model`: {e}"))?;
        }
        Ok(s)
    }

    pub(crate) fn allows_builtin(&self, name: &str) -> bool {
        self.tools
            .as_ref()
            .is_none_or(|tools| tools.iter().any(|tool| tool == name))
    }

    pub(crate) fn check_model_scope(&self, model: &str) -> Result<ModelId, LlmError> {
        let id = ModelId::parse(model)?;
        if let Some(provider) = &self.provider
            && &id.provider != provider
        {
            return Err(LlmError::Config(format!(
                "model `{model}` must use this agent's provider `{provider}`"
            )));
        }
        Ok(id)
    }

    pub(crate) fn resolve_model(
        &self,
        registry: &Registry,
        model: &str,
    ) -> Result<Resolved, LlmError> {
        if self.provider.is_some() {
            self.check_model_scope(model)?;
        }
        registry.resolve(model)
    }

    /// Whether a new session asks the model for a title (`titles`).
    pub fn titles_on(&self) -> bool {
        self.titles.unwrap_or(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(v: Value) -> Result<NativeSettings, String> {
        match v {
            Value::Object(m) => NativeSettings::parse(&m),
            _ => unreachable!(),
        }
    }

    #[test]
    fn parses_the_documented_shape() {
        let s = parse(json!({
            "model": "p/m",
            "effort": "high",
            "permission_mode": "plan",
            "permissions": [{"action": "execute", "resource": "git diff*", "effect": "allow"}],
            "mcp": ["github"],
            "limits": {"max_model_calls": 5, "context_tokens": 1000}
        }))
        .unwrap();
        assert_eq!(s.limits.max_model_calls, 5);
        assert_eq!(s.limits.keep_recent_turns, 2);
        assert_eq!(s.permission_mode, Some(PermissionMode::Plan));
        assert!(s.titles_on());
        assert_eq!(s.title_model, None);
    }

    #[test]
    fn parses_the_title_settings() {
        let s = parse(json!({"titles": false, "title_model": "p/small"})).unwrap();
        assert!(!s.titles_on());
        assert_eq!(s.title_model.as_deref(), Some("p/small"));
        assert!(parse(json!({"titles": true})).unwrap().titles_on());
        assert!(parse(json!({"titles": "no"})).is_err());
        let e = parse(json!({"title_model": "small"})).unwrap_err();
        assert!(e.contains("title_model"), "{e}");
        assert!(parse(json!({"title_model": ""})).is_err());
    }

    #[test]
    fn accepts_an_agent_files_mode() {
        for mode in ["primary", "subagent", "all"] {
            let s = parse(json!({"mode": mode})).unwrap();
            assert!(s.mode.is_some());
        }
        assert!(parse(json!({"mode": "sometimes"})).is_err());
    }

    #[test]
    fn rejects_what_it_does_not_understand() {
        let e = parse(json!({"modle": "x"})).unwrap_err();
        assert!(e.contains("modle"), "{e}");
        assert!(parse(json!({"effort": "extreme"})).is_err());
        assert!(parse(json!({"permission_mode": "auto"})).is_err());
        assert!(parse(json!({"limits": {"max_calls": 1}})).is_err());
        let e =
            parse(json!({"permissions": [{"action": "fly", "resource": "*", "effect": "allow"}]}))
                .unwrap_err();
        assert!(e.contains("fly"), "{e}");
    }
}
