//! What a running tool can ask of its caller: the workspace root, permission,
//! a place to stream output, and cancellation.
//!
//! The native loop (`ac-agent`) implements [`ToolContext`] once per tool
//! call. The rule engine that answers [`ToolContext::permit`] lives there
//! (agents.md section 8.3); this crate only says what is being asked.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

/// The action a tool wants to take, as named in permission rules
/// (agents.md section 8.3). `task` belongs to the loop's subagent tool and
/// is not used here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Read a file or list a directory. Resource: a path.
    Read,
    /// Create or change a file. Resource: a path.
    Edit,
    /// Run a command. Resource: the command line.
    Execute,
    /// Fetch a URL. Resource: the URL.
    Fetch,
    /// Call a tool on an MCP server. Resource: `server:tool`.
    Mcp,
}

impl Action {
    /// The rule-file spelling: `read`, `edit`, `execute`, `fetch`, `mcp`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Execute => "execute",
            Self::Fetch => "fetch",
            Self::Mcp => "mcp",
        }
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One permission question a tool asks before it acts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionAsk {
    /// What the tool wants to do.
    pub action: Action,
    /// What it wants to do it to: an absolute path (for `read` and `edit`),
    /// a command line, a URL, or `server:tool`.
    pub resource: String,
    /// True when `resource` is a path outside the workspace root (after
    /// following symlinks). File tools refuse such a path unless the answer
    /// is [`Permission::Allow`]; a rule engine should not allow these by
    /// default.
    pub outside_workspace: bool,
    /// For `fetch`: true when the URL's host is, or resolves to, a
    /// loopback, link-local, private-range or cloud metadata address. A rule
    /// engine should refuse such a fetch unless a rule names that host.
    pub private_network: bool,
    /// A one-line description for a person, for example
    /// ``Run `cargo test` ``.
    pub title: String,
}

/// The answer to a [`PermissionAsk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Permission {
    /// Go ahead.
    Allow,
    /// Do not. `reason` is shown to the model, for example the note a person
    /// wrote when declining.
    Deny {
        /// Why, if known.
        reason: Option<String>,
    },
}

impl Permission {
    /// A denial without a reason.
    pub fn deny() -> Self {
        Self::Deny { reason: None }
    }

    /// True for [`Permission::Allow`].
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// What the rules say about an action without asking anyone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// Allowed without asking.
    Allow,
    /// A person would be asked.
    Ask,
    /// Refused.
    Deny,
}

/// A non-interactive view of the rules, for tools that touch many
/// resources in one call (search and listing check every file).
pub trait RuleCheck: Send + Sync {
    /// The decision for `action` on `resource` (an absolute path for
    /// `read` and `edit`), without asking anyone.
    fn check(&self, action: Action, resource: &str) -> Check;
}

/// What a tool can use while it runs. One per tool call.
#[async_trait]
pub trait ToolContext: Send + Sync {
    /// The workspace root (project directory or worktree). Absolute.
    fn workspace_root(&self) -> &Path;

    /// Ask whether the tool may take an action. May wait for a person.
    async fn permit(&self, ask: PermissionAsk) -> Permission;

    /// The rules as they stand now, to check many resources without asking
    /// (see [`RuleCheck`]).
    async fn rules(&self) -> Arc<dyn RuleCheck>;

    /// Stream a chunk of output while the tool runs (for a `terminal` block,
    /// the `output` delta channel). The final result carries the full,
    /// possibly shortened, output as well.
    fn output(&self, chunk: &str);

    /// Cancelled when the call should stop (interrupt, turn end). Tools
    /// watch it and stop promptly, killing anything they started.
    fn cancellation(&self) -> CancellationToken;
}
