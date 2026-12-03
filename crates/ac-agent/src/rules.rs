//! Permission rules (agents.md section 8.3).
//!
//! A rule is `{action, resource, effect}`. Rules are evaluated last match
//! wins over these layers, in order:
//!
//! 1. built-in defaults for the session's permission mode ([`defaults`]);
//! 2. the user config's rules;
//! 3. the project config's rules;
//! 4. the agent file's rules;
//! 5. rules saved from "always allow" answers (per project, on disk);
//! 6. rules from "allow for this session" answers (in memory).
//!
//! When nothing matches the answer is `ask`. A `deny` that wins within the
//! user and project layers is final: no agent rule, saved rule or session
//! rule can override it.
//!
//! Resources are globs. For `read` and `edit` the resource is an absolute
//! path; a relative pattern is taken relative to the workspace root, so
//! `**` means "anything in the workspace" and `/**` means "any path at
//! all". `*` stays inside one path segment there. For `execute` (a command
//! line), `fetch` (a URL), `mcp` (`server:tool`) and `task` (an agent id),
//! `*` matches any text.

use std::path::{Path, PathBuf};

use ac_protocol::model::PermissionMode;
use globset::{GlobBuilder, GlobMatcher};
use serde::{Deserialize, Serialize};

/// What a rule is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleAction {
    /// Reading files. Resource: a path.
    Read,
    /// Creating or changing files. Resource: a path.
    Edit,
    /// Running commands. Resource: the command line.
    Execute,
    /// Fetching URLs. Resource: the URL.
    Fetch,
    /// Calling MCP tools. Resource: `server:tool`.
    Mcp,
    /// Running a subagent. Resource: the agent id.
    Task,
}

impl RuleAction {
    /// True for actions whose resource is a path.
    pub fn is_path(self) -> bool {
        matches!(self, Self::Read | Self::Edit)
    }
}

impl From<ac_tools::Action> for RuleAction {
    fn from(a: ac_tools::Action) -> Self {
        match a {
            ac_tools::Action::Read => Self::Read,
            ac_tools::Action::Edit => Self::Edit,
            ac_tools::Action::Execute => Self::Execute,
            ac_tools::Action::Fetch => Self::Fetch,
            ac_tools::Action::Mcp => Self::Mcp,
        }
    }
}

/// What a matching rule decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Go ahead without asking.
    Allow,
    /// Ask the person.
    Ask,
    /// Refuse.
    Deny,
}

/// One permission rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// What it is about.
    pub action: RuleAction,
    /// A glob over the resource.
    pub resource: String,
    /// What it decides.
    pub effect: Effect,
}

impl Rule {
    /// A rule.
    pub fn new(action: RuleAction, resource: impl Into<String>, effect: Effect) -> Self {
        Self {
            action,
            resource: resource.into(),
            effect,
        }
    }

    /// A rule matching exactly one resource (glob characters escaped).
    pub fn exact(action: RuleAction, resource: &str, effect: Effect) -> Self {
        Self::new(action, globset::escape(resource), effect)
    }
}

/// Where a rule came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Layer {
    /// Built-in defaults for the permission mode.
    Default,
    /// The user's config.
    User,
    /// The project's config.
    Project,
    /// The agent file.
    Agent,
    /// Saved from "always allow".
    Saved,
    /// "Allow for this session".
    Session,
}

/// The rule that decided, and the decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// The effect.
    pub effect: Effect,
    /// The layer of the deciding rule; `None` when no rule matched.
    pub layer: Option<Layer>,
}

/// The built-in default rules for a permission mode.
pub fn defaults(mode: &PermissionMode) -> Vec<Rule> {
    use Effect::{Allow, Ask, Deny};
    use RuleAction::{Edit, Execute, Fetch, Mcp, Read, Task};
    if *mode == PermissionMode::FullAccess {
        return vec![
            Rule::new(Read, "/**", Allow),
            Rule::new(Edit, "/**", Allow),
            Rule::new(Execute, "*", Allow),
            Rule::new(Fetch, "*", Allow),
            Rule::new(Mcp, "*", Allow),
            Rule::new(Task, "*", Allow),
        ];
    }
    let mut rules = vec![
        Rule::new(Read, "/**", Ask),
        Rule::new(Read, "**", Allow),
        Rule::new(Edit, "/**", Ask),
        Rule::new(Execute, "*", Ask),
        Rule::new(Fetch, "*", Ask),
        Rule::new(Mcp, "*", Ask),
        Rule::new(Task, "*", Allow),
    ];
    match mode {
        PermissionMode::AcceptEdits => rules.push(Rule::new(Edit, "**", Allow)),
        PermissionMode::Plan => {
            rules.push(Rule::new(Edit, "/**", Deny));
            rules.push(Rule::new(Execute, "*", Deny));
        }
        _ => {}
    }
    rules
}

#[derive(Debug, Clone)]
struct Compiled {
    rule: Rule,
    layer: Layer,
    matcher: Option<GlobMatcher>,
    universal: bool,
}

/// A compiled set of rules, for one workspace.
#[derive(Debug, Clone, Default)]
pub struct RuleSet {
    rules: Vec<Compiled>,
}

fn is_universal(pattern: &str) -> bool {
    matches!(pattern, "*" | "**" | "/**")
}

fn compile(rule: &Rule, root: &Path) -> Option<GlobMatcher> {
    let pattern = if rule.action.is_path() && !rule.resource.starts_with('/') {
        let root = globset::escape(&root.to_string_lossy());
        let rel = rule.resource.trim_start_matches("./");
        if rel == "*" || rel == "**" {
            // The root itself as well as everything under it.
            let root = root.trim_end_matches('/');
            format!("{{{root},{root}/**}}")
        } else {
            format!("{}/{rel}", root.trim_end_matches('/'))
        }
    } else {
        rule.resource.clone()
    };
    GlobBuilder::new(&pattern)
        .literal_separator(rule.action.is_path())
        .backslash_escape(true)
        .build()
        .ok()
        .map(|g| g.compile_matcher())
}

/// Checks that every rule's resource is a valid glob.
pub fn validate(rules: &[Rule]) -> Result<(), String> {
    for r in rules {
        if compile(r, Path::new("/")).is_none() {
            return Err(format!(
                "permission rule resource `{}` is not a valid glob",
                r.resource
            ));
        }
    }
    Ok(())
}

impl RuleSet {
    /// An empty set (everything asks).
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a layer of rules. Layers must be added in order. A rule whose
    /// glob does not compile never matches.
    pub fn push_layer(&mut self, layer: Layer, rules: &[Rule], root: &Path) {
        for rule in rules {
            self.rules.push(Compiled {
                rule: rule.clone(),
                layer,
                matcher: compile(rule, root),
                universal: is_universal(&rule.resource),
            });
        }
    }

    /// Builds the whole set for a workspace.
    pub fn build(root: &Path, layers: &[(Layer, &[Rule])]) -> Self {
        let mut set = Self::new();
        for (layer, rules) in layers {
            set.push_layer(*layer, rules, root);
        }
        set
    }

    /// Decides an action on a resource. See the module documentation.
    pub fn evaluate(&self, action: RuleAction, resource: &str) -> Decision {
        let mut config_win: Option<&Compiled> = None;
        let mut last: Option<&Compiled> = None;
        for c in &self.rules {
            if c.rule.action != action {
                continue;
            }
            if !c.matcher.as_ref().is_some_and(|m| m.is_match(resource)) {
                continue;
            }
            if c.layer <= Layer::Project {
                config_win = Some(c);
            }
            last = Some(c);
        }
        if let Some(c) = config_win
            && c.rule.effect == Effect::Deny
            && c.layer >= Layer::User
        {
            return Decision {
                effect: Effect::Deny,
                layer: Some(c.layer),
            };
        }
        match last {
            Some(c) => Decision {
                effect: c.rule.effect,
                layer: Some(c.layer),
            },
            None => Decision {
                effect: Effect::Ask,
                layer: None,
            },
        }
    }

    /// True when the rules deny an action on every resource, so a tool for
    /// it is not offered to the model at all.
    pub fn denies_outright(&self, action: RuleAction) -> bool {
        let fold = |only_config: bool| {
            let mut denied = false;
            for c in self.rules.iter().filter(|c| c.rule.action == action) {
                if only_config && !(Layer::User..=Layer::Project).contains(&c.layer) {
                    continue;
                }
                if c.universal && c.rule.effect == Effect::Deny {
                    denied = true;
                } else if c.rule.effect != Effect::Deny {
                    denied = false;
                }
            }
            denied
        };
        fold(true) || fold(false)
    }
}

/// The canonical workspace root used for path rules. Falls back to the path
/// as given when it cannot be resolved.
pub fn canonical_root(cwd: &Path) -> PathBuf {
    std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf())
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
