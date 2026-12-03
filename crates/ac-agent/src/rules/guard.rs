//! Paths that no permission mode and no broad allow covers.
//!
//! - Anything inside a git directory (a path component `.git`, in any
//!   case): its configuration can hold tokens and can make git run
//!   commands (hooks, filters, `core.fsmonitor`). Reading and writing there
//!   ask.
//! - The agent's own configuration and rule files: anything under a
//!   `.agentcode` directory (project config and agent files), the
//!   project's `AGENTS.md` (read into the system prompt), and the
//!   directories the driver is told to protect (the user config directory
//!   and the driver's state directory, which holds the saved "always allow"
//!   rules). Writing there asks.
//!
//! An `allow` covers such a path only when it comes from the user's config
//! or from a person's own answer (saved or for the session) and its pattern
//! names the protected part itself (`.git`, `.agentcode`, `AGENTS.md` or the
//! protected directory). Mode defaults, `**`, `/**`, project and agent-file
//! allows never do. Only `full_access` lifts this. A `deny` applies as
//! usual, so plan mode refuses these writes like any other.

use std::path::{Path, PathBuf};

use super::{Layer, RuleAction, escape};

/// Why a path is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Protected {
    /// Inside a git directory.
    GitDir,
    /// The agent's configuration, rules or instructions.
    AgentConfig,
}

fn is_component(c: &str, name: &str) -> bool {
    c.eq_ignore_ascii_case(name)
}

/// Whether `action` on `path` (absolute, resolved) touches a protected
/// path.
pub(crate) fn protected(
    action: RuleAction,
    path: &str,
    root: &Path,
    dirs: &[PathBuf],
) -> Option<Protected> {
    let p = Path::new(path);
    let names = || p.components().filter_map(|c| c.as_os_str().to_str());
    if names().any(|c| is_component(c, ".git")) {
        return Some(Protected::GitDir);
    }
    if action != RuleAction::Edit {
        return None;
    }
    if names().any(|c| is_component(c, ".agentcode")) {
        return Some(Protected::AgentConfig);
    }
    let agents_md = p.parent() == Some(root)
        && p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("AGENTS.md"));
    if agents_md || dirs.iter().any(|d| p.starts_with(d)) {
        return Some(Protected::AgentConfig);
    }
    None
}

/// Whether an allow from `layer` with pattern `resource` covers a protected
/// path of kind `kind`.
pub(crate) fn lifts(layer: Layer, resource: &str, kind: Protected, dirs: &[PathBuf]) -> bool {
    if !matches!(layer, Layer::User | Layer::Saved | Layer::Session) {
        return false;
    }
    let parts = || resource.split('/');
    match kind {
        Protected::GitDir => parts().any(|c| is_component(c, ".git")),
        Protected::AgentConfig => {
            parts().any(|c| is_component(c, ".agentcode"))
                || parts().any(|c| is_component(c, "AGENTS.md"))
                || dirs
                    .iter()
                    .any(|d| resource.starts_with(&escape(&d.to_string_lossy())))
        }
    }
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
