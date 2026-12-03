//! Permission rules (agents.md section 8.3).
//!
//! A rule is `{action, resource, effect}`. Rules are evaluated last match
//! wins over these layers, in order:
//!
//! 1. built-in defaults for the session's permission mode ([`defaults`]);
//! 2. the user config's rules;
//! 3. the project config's rules;
//! 4. for a subagent, the agent rules of each agent that started it, one
//!    list per ancestor ([`Layer::Inherited`]); only their `deny` and
//!    `ask` decisions count, never their `allow`s;
//! 5. the agent file's rules;
//! 6. rules saved from "always allow" answers (per project, on disk);
//! 7. rules from "allow for this session" answers (in memory).
//!
//! When nothing matches the answer is `ask`. A `deny` that wins within the
//! user and project layers is final: no agent rule, saved rule or session
//! rule can override it. So is a `deny` an ancestor's list decides, and an
//! `ask` it decides is lifted only by a person's saved or session answer. Likewise a `deny` from the permission
//! mode's defaults (plan mode is read-only) is not lifted by a saved or
//! session answer; an agent file's rule may still lift it (`git diff` in a
//! planning agent).
//!
//! # Paths
//!
//! For `read` and `edit` the resource is an absolute path; a relative
//! pattern is taken relative to the workspace root, so `**` means
//! "anything in the workspace" and `/**` means "any path at all". `*` stays
//! inside one path segment there. A `deny` or `ask` path pattern also
//! matches regardless of case (on a case-insensitive file system
//! `SECRETS/key` is `secrets/key`); an `allow` matches case exactly. Some
//! paths are protected whatever the patterns say: see [`guard`] (git
//! directories, the agent's own configuration and rule files).
//!
//! # URLs
//!
//! For `fetch` the resource is a URL and a pattern is matched part by part:
//! see [`fetch`]. A fetch whose host is a loopback, link-local, private or
//! cloud metadata address is refused unless an `allow` names that host
//! literally ([`RuleSet::evaluate_private_fetch`]); `*` and host globs do
//! not reach it, in any mode. For `mcp` (`server:tool`) and `task` (an
//! agent id) `*` matches any text.
//!
//! # Commands
//!
//! For `execute` the resource is the command line, read as bash reads it
//! (see [`shell`], [`command`] and [`exec`]); rules apply to each simple
//! command of the line. A pattern ending in a word and `*` (`git diff*`)
//! allows that word followed by nothing or by a space: `git diff --stat`,
//! not `git difftool`.
//!
//! What a pattern allow such as `git diff*` promises: every simple command
//! of the line starts with those words and has no expansion or
//! substitution, no redirection that writes a file (other than to
//! `/dev/null` or the standard streams), no variable assignment in front,
//! no glob that could expand to an option, and none of the arguments in
//! [`command::risky_option`] that turn a reading command into one that
//! writes files or runs commands (`--output`, `--no-index`, `git -c`,
//! `-exec`, `sed -i`, …). Anything else asks. What it does not promise: it
//! does not confine the command's other arguments, so `cat*` reads any
//! file the server can read, and a command that runs project files
//! (`make`, `cargo test`, `npm test`) runs whatever the agent wrote into
//! them. Prefer exact rules (`git diff --stat`) where you can.
//!
//! A `deny` (or `ask`) for a command is a guard rail, not a sandbox. It is
//! checked against every simple command, including those in substitutions,
//! `bash -c`/`eval` strings, `find -exec` and behind wrappers (`env`,
//! `command`, `sudo`, `xargs`, `nice`, `timeout`, …), with assignments in
//! front removed and the command word also taken by its base name and in
//! lower case, so ` rm`, `\rm`, `/bin/rm`, `env rm` and `x=1 rm` all meet
//! `rm *`; a line the reader cannot account for, or a command whose program
//! is only known when bash runs it (`$(echo rm)`, `{rm,x}`, `/bin/r?`, a
//! wrapper given an expansion), asks instead of slipping past it. But any program can start any other (`python -c`, a script, a
//! `Makefile`), and no rule over command text sees that: a command deny
//! does not contain an agent that may also run arbitrary commands.

mod command;
mod compiled;
mod exec;
pub mod fetch;
pub mod guard;
mod risky;
mod shell;

use std::path::{Path, PathBuf};

use ac_protocol::model::PermissionMode;
use serde::{Deserialize, Serialize};

use compiled::{Compiled, compile};
use fetch::FetchUrl;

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
        Self::new(action, escape(resource), effect)
    }
}

/// Escapes every glob metacharacter of `s`, backslash included (rules are
/// compiled with backslash escapes on), so the pattern matches exactly `s`.
pub fn escape(s: &str) -> String {
    globset::escape(&s.replace('\\', "\\\\"))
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
    /// The agent rules of the agents that started a subagent (each call of
    /// [`RuleSet::push_layer`] with this layer is one ancestor's list).
    Inherited,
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

/// A compiled set of rules, for one workspace.
#[derive(Debug, Clone, Default)]
pub struct RuleSet {
    rules: Vec<Compiled>,
    root: PathBuf,
    full_access: bool,
    protected_dirs: Vec<PathBuf>,
    /// Inherited groups pushed so far.
    groups: usize,
}

/// Checks that every rule's resource is a valid glob.
pub fn validate(rules: &[Rule]) -> Result<(), String> {
    for r in rules {
        if compile(r, Path::new("/"), false).is_none() {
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

    /// A set holding the defaults of `mode` for the workspace at `root`;
    /// add the other layers with [`RuleSet::push_layer`].
    pub fn for_mode(mode: &PermissionMode, root: &Path) -> Self {
        let mut set = Self::new();
        set.full_access = *mode == PermissionMode::FullAccess;
        set.push_layer(Layer::Default, &defaults(mode), root);
        set
    }

    /// Also protects writes under these directories (see [`guard`]).
    pub fn protect(&mut self, dirs: &[PathBuf]) {
        self.protected_dirs.extend(dirs.iter().cloned());
    }

    /// Adds a layer of rules. Layers must be added in order. A rule whose
    /// glob does not compile never matches.
    pub fn push_layer(&mut self, layer: Layer, rules: &[Rule], root: &Path) {
        if self.rules.is_empty() {
            self.root = root.to_path_buf();
        }
        // Each inherited list is its own group, decided on its own.
        let group = if layer == Layer::Inherited {
            self.groups += 1;
            self.groups
        } else {
            0
        };
        for rule in rules {
            let mut c = Compiled::new(rule, layer, root);
            c.group = group;
            self.rules.push(c);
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
        match action {
            RuleAction::Execute => self.evaluate_execute(resource),
            RuleAction::Read | RuleAction::Edit => self.evaluate_path(action, resource),
            _ => self.evaluate_one(action, resource).0,
        }
    }

    /// Decides a fetch of a URL whose host is a loopback, link-local,
    /// private or metadata address: allowed only by an `allow` that names
    /// the host literally (not by `*`, a host glob or a mode default);
    /// otherwise refused, without asking.
    pub fn evaluate_private_fetch(&self, url: &str) -> Decision {
        let (d, rule) = self.evaluate_one(RuleAction::Fetch, url);
        let named = rule.is_some_and(|c| {
            c.layer != Layer::Default && c.url.as_ref().is_some_and(|p| p.literal_host)
        });
        if d.effect == Effect::Allow && named {
            return d;
        }
        Decision {
            effect: Effect::Deny,
            layer: d.layer,
        }
    }

    /// A path decision, with the protected paths of [`guard`].
    fn evaluate_path(&self, action: RuleAction, path: &str) -> Decision {
        let (d, rule) = self.evaluate_one(action, path);
        if d.effect != Effect::Allow || self.full_access {
            return d;
        }
        let Some(kind) = guard::protected(action, path, &self.root, &self.protected_dirs) else {
            return d;
        };
        if rule.is_some_and(|c| guard::lifts(c.layer, &c.rule.resource, kind, &self.protected_dirs))
        {
            return d;
        }
        Decision {
            effect: Effect::Ask,
            layer: d.layer,
        }
    }

    /// Last match wins, with the final config and inherited denies and the
    /// plan-mode guard described in the module documentation.
    fn evaluate_one(&self, action: RuleAction, resource: &str) -> (Decision, Option<&Compiled>) {
        let url = (action == RuleAction::Fetch)
            .then(|| FetchUrl::parse(resource))
            .flatten();
        let mut config_win: Option<&Compiled> = None;
        let mut default_win: Option<&Compiled> = None;
        let mut last: Option<&Compiled> = None;
        // The last match of each inherited group (one per ancestor agent).
        let mut inherited: Vec<&Compiled> = Vec::new();
        for c in &self.rules {
            if c.rule.action != action || !c.matches(resource, url.as_ref()) {
                continue;
            }
            if c.layer == Layer::Inherited {
                match inherited.iter_mut().find(|i| i.group == c.group) {
                    Some(slot) => *slot = c,
                    None => inherited.push(c),
                }
                continue;
            }
            if c.layer <= Layer::Project {
                config_win = Some(c);
            }
            if c.layer == Layer::Default {
                default_win = Some(c);
            }
            last = Some(c);
        }
        let decided = |c: &Compiled, effect: Effect| Decision {
            effect,
            layer: Some(c.layer),
        };
        if let Some(c) = config_win
            && c.rule.effect == Effect::Deny
            && c.layer >= Layer::User
        {
            return (decided(c, Effect::Deny), Some(c));
        }
        // What an ancestor agent's rules decide still holds: its deny is
        // final, and its ask is lifted only by a person's answer.
        if let Some(i) = inherited.iter().find(|i| i.rule.effect == Effect::Deny) {
            return (decided(i, Effect::Deny), Some(i));
        }
        if let Some(i) = inherited.iter().find(|i| i.rule.effect == Effect::Ask)
            && last.is_none_or(|l| l.rule.effect == Effect::Allow && l.layer < Layer::Saved)
        {
            return (decided(i, Effect::Ask), Some(i));
        }
        // A mode's built-in deny (plan mode is read-only) is not lifted by
        // an answer saved in another mode or given for the session.
        if let (Some(d), Some(l)) = (default_win, last)
            && d.rule.effect == Effect::Deny
            && l.layer >= Layer::Saved
        {
            return (decided(d, Effect::Deny), Some(d));
        }
        match last {
            Some(c) => (decided(c, c.rule.effect), Some(c)),
            None => (
                Decision {
                    effect: Effect::Ask,
                    layer: None,
                },
                None,
            ),
        }
    }

    /// True when the rules deny an action on every resource, so a tool for
    /// it is not offered to the model at all.
    pub fn denies_outright(&self, action: RuleAction) -> bool {
        let fold = |keep: &dyn Fn(&Compiled) -> bool| {
            let mut denied = false;
            for c in self
                .rules
                .iter()
                .filter(|c| c.rule.action == action && keep(c))
            {
                if c.universal && c.rule.effect == Effect::Deny {
                    denied = true;
                } else if c.rule.effect != Effect::Deny {
                    denied = false;
                }
            }
            denied
        };
        fold(&|c| (Layer::User..=Layer::Project).contains(&c.layer))
            || fold(&|c| c.layer != Layer::Inherited)
            || (1..=self.groups).any(|g| fold(&|c| c.layer == Layer::Inherited && c.group == g))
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
