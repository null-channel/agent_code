//! The tools offered to the model on one request.
//!
//! The candidates are the session's [`ToolRegistry`] (built-ins and MCP
//! tools) plus tools the loop implements itself: `question` (asks the
//! person structured questions), `request_access` (asks for a sandbox grant)
//! and `task` (runs a subagent). A candidate
//! whose action the rules deny outright is left out; an MCP tool is left out
//! when its `server:tool` is denied or its server is not among the loop's.
//! Names are translated once for the whole candidate list
//! ([`crate::names`]), so a tool keeps its model-facing name for the whole
//! session whatever the permission mode.

use ac_llm::ToolDefinition;
use ac_protocol::model::ToolKind;
use ac_tools::{ToolSpec, builtin::builtin_tools};
use serde_json::json;

use crate::names::ToolNames;
use crate::rules::{Effect, RuleAction, RuleSet};
use crate::settings::AgentDefinition;

/// The name of the question tool.
pub const QUESTION: &str = "question";
/// The name of the subagent tool.
pub const TASK: &str = "task";

/// Every selectable built-in tool for a provider-scoped agent.
pub fn builtin_tool_names() -> Vec<String> {
    builtin_tools()
        .into_iter()
        .map(|tool| tool.spec().name)
        .chain(std::iter::once(QUESTION.to_owned()))
        .collect()
}

/// Who runs a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolImpl {
    /// The session's tool registry.
    Registry,
    /// Ask the daemon for additional sandbox access.
    Access,
    /// The question tool.
    Question,
    /// The subagent tool.
    Task,
}

/// One tool offered to the model.
#[derive(Debug, Clone)]
pub(crate) struct Offered {
    pub spec: ToolSpec,
    pub imp: ToolImpl,
    pub model_name: String,
}

/// The tools of one request.
#[derive(Debug, Clone, Default)]
pub(crate) struct ToolSet {
    pub tools: Vec<Offered>,
    pub names: ToolNames,
}

/// The action and the fixed resource (for MCP tools) a tool's calls are
/// checked against, from its kind.
pub(crate) fn action_of(spec: &ToolSpec) -> Option<(RuleAction, Option<String>)> {
    Some(match spec.kind {
        ToolKind::Read | ToolKind::Search => (RuleAction::Read, None),
        ToolKind::Edit | ToolKind::Delete | ToolKind::Move => (RuleAction::Edit, None),
        ToolKind::Execute => (RuleAction::Execute, None),
        ToolKind::Fetch => (RuleAction::Fetch, None),
        ToolKind::Subagent => (RuleAction::Task, None),
        ToolKind::Mcp => (RuleAction::Mcp, Some(mcp_resource(&spec.name))),
        _ => return None,
    })
}

/// `server/tool` as the rule resource `server:tool`.
pub(crate) fn mcp_resource(name: &str) -> String {
    match name.split_once('/') {
        Some((s, t)) => format!("{s}:{t}"),
        None => name.to_owned(),
    }
}

/// The spec of the question tool.
pub(crate) fn question_spec() -> ToolSpec {
    ToolSpec {
        name: QUESTION.to_owned(),
        description: "Ask the person one or more questions and wait for the answers. Use it \
                      when you need a decision or information only they have; do not use it \
                      for things you can find out yourself. Give options when the answer is \
                      a choice."
            .to_owned(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "questions": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "header": {"type": "string", "description": "A short label, for example `Branch`."},
                            "question": {"type": "string"},
                            "options": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "label": {"type": "string"},
                                        "description": {"type": "string"}
                                    },
                                    "required": ["label"],
                                    "additionalProperties": false
                                }
                            },
                            "multi": {"type": "boolean", "description": "Several options may be chosen."},
                            "allow_other": {"type": "boolean", "description": "Free text is accepted too."}
                        },
                        "required": ["question"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["questions"],
            "additionalProperties": false
        }),
        kind: ToolKind::Other,
        read_only: false,
    }
}

fn access_spec() -> ToolSpec {
    ToolSpec {
        name: "request_access".into(),
        description: "Ask the administrator for one additional sandbox resource. Explain why it \
            is needed. Use a canonical absolute path, a single DNS hostname, a TCP port, or a \
            nono credential service name. Never send a secret. Write access includes read access. \
            Directory access is recursive. New permissions apply on the next turn."
            .into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "kind": {"type": "string", "enum": [
                    "read_file", "write_file", "read_directory", "write_directory",
                    "domain", "connect_port", "credential"
                ]},
                "resource": {"type": "string", "minLength": 1, "maxLength": 1024},
                "reason": {"type": "string", "minLength": 1, "maxLength": 1024}
            },
            "required": ["kind", "resource", "reason"],
            "additionalProperties": false
        }),
        kind: ToolKind::Other,
        read_only: false,
    }
}

/// The spec of the task tool, listing the subagents it can run.
pub(crate) fn task_spec(subagents: &[AgentDefinition]) -> ToolSpec {
    let mut description = "Run a subagent: another agent that works on a self-contained task \
                           in its own conversation and returns its final answer. Give it \
                           everything it needs in `prompt`; it does not see this \
                           conversation. Available agents:"
        .to_owned();
    for a in subagents {
        description.push_str(&format!(
            "\n- {}: {}",
            a.id,
            a.description.as_deref().unwrap_or("(no description)")
        ));
    }
    let ids: Vec<&str> = subagents.iter().map(|a| a.id.as_str()).collect();
    ToolSpec {
        name: TASK.to_owned(),
        description,
        input_schema: json!({
            "type": "object",
            "properties": {
                "agent": {"type": "string", "enum": ids},
                "description": {"type": "string", "description": "A few words saying what the task is."},
                "prompt": {"type": "string", "description": "The task, in full."}
            },
            "required": ["agent", "prompt"],
            "additionalProperties": false
        }),
        kind: ToolKind::Subagent,
        read_only: false,
    }
}

impl ToolSet {
    /// Builds the set. `mcp_servers` limits MCP tools to those servers
    /// (`None`: all); `subagents` is empty when the task tool is off.
    pub fn build(
        registry_specs: Vec<ToolSpec>,
        rules: &RuleSet,
        mcp_servers: Option<&[String]>,
        subagents: &[AgentDefinition],
        questions: bool,
        access: bool,
    ) -> Self {
        let mut candidates: Vec<(ToolSpec, ToolImpl)> = registry_specs
            .into_iter()
            .map(|s| (s, ToolImpl::Registry))
            .collect();
        if access {
            candidates.push((access_spec(), ToolImpl::Access));
        }
        if questions {
            candidates.push((question_spec(), ToolImpl::Question));
        }
        candidates.push((task_spec(subagents), ToolImpl::Task));
        let names = ToolNames::new(candidates.iter().map(|(s, _)| s.name.as_str()));
        let mut tools = Vec::new();
        for (spec, imp) in candidates {
            if imp == ToolImpl::Task && subagents.is_empty() {
                continue;
            }
            if let Some((action, resource)) = action_of(&spec) {
                let hidden = match &resource {
                    Some(r) => {
                        let server = spec.name.split('/').next().unwrap_or_default();
                        mcp_servers.is_some_and(|list| !list.iter().any(|s| s == server))
                            || rules.evaluate(action, r).effect == Effect::Deny
                    }
                    None => rules.denies_outright(action),
                };
                if hidden {
                    continue;
                }
            }
            let Some(model_name) = names.to_model(&spec.name).map(str::to_owned) else {
                continue;
            };
            tools.push(Offered {
                spec,
                imp,
                model_name,
            });
        }
        Self { tools, names }
    }

    /// The tool definitions for the request, in a stable order.
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.tools
            .iter()
            .map(|t| ToolDefinition {
                name: t.model_name.clone(),
                description: t.spec.description.clone(),
                input_schema: t.spec.input_schema.clone(),
            })
            .collect()
    }

    /// The tool a model-facing name stands for, if offered.
    pub fn by_model(&self, name: &str) -> Option<&Offered> {
        self.tools.iter().find(|t| t.model_name == name)
    }

    /// The internal name for a model-facing name (the name itself when
    /// unknown).
    pub fn internal_name(&self, model_name: &str) -> String {
        self.names
            .from_model(model_name)
            .unwrap_or(model_name)
            .to_owned()
    }
}
