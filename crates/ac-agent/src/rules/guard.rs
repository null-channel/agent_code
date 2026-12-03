//! Paths that no permission mode and no broad allow covers.
//!
//! - Anything inside a git directory (a path component `.git`, in any
//!   case): its configuration can hold tokens and can make git run
//!   commands (hooks, filters, `core.fsmonitor`). Reading and writing there
//!   ask.
//! - Writing a file named `HEAD`, or anything inside a directory that git
//!   would take for a git directory (it holds a `HEAD` file and an
//!   `objects` directory or a `commondir` file): git finds a repository by
//!   that shape, not by the name `.git`, so planting `HEAD`, `config`,
//!   `objects/` and `refs/` in a workspace that is not a repository makes
//!   the next `git` there (an allowed `git diff`, a shell prompt) read
//!   that `config` and run its `core.fsmonitor`. A person's own answer for
//!   the exact path, or a user-config allow naming the path without `*`,
//!   lifts it.
//! - The agent's own configuration and rule files: anything under a
//!   `.agentcode` directory (project config and agent files), and wherever
//!   the session root's `.agentcode` resolves to (it may be a symbolic
//!   link), in every session whether the project is trusted or not, the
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
    /// A git directory's `HEAD`, or inside a directory shaped like one.
    GitShaped,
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
    if git_shaped(p) {
        return Some(Protected::GitShaped);
    }
    if names().any(|c| is_component(c, ".agentcode")) || in_root_config(p, root) {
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

/// Whether `p` is inside the session root's own `.agentcode` directory as
/// it resolves now. Resolved on every check, in every session, trusted
/// project or not: when `.agentcode` is a symbolic link (made before the
/// session opened or during it), a resolved path no longer names
/// `.agentcode`, and the server reads the project's configuration through
/// the link. A link whose target does not exist yet is followed the way a
/// tool's path is ([`ac_tools::paths::resolve`]): writing into that target
/// creates the directory the server would then read.
fn in_root_config(p: &Path, root: &Path) -> bool {
    if root.as_os_str().is_empty() {
        return false;
    }
    let dir = root.join(".agentcode");
    if std::fs::symlink_metadata(&dir).is_err() {
        return false;
    }
    match std::fs::canonicalize(&dir) {
        Ok(d) => p.starts_with(d),
        // A dangling link: where writing through it would go. (A loop
        // resolves to nothing, and no write can go through it either.)
        Err(_) => ac_tools::paths::resolve(root, ".agentcode").is_ok_and(|r| p.starts_with(r.path)),
    }
}

/// Whether writing `p` makes or changes something git takes for a git
/// directory: a file named `HEAD`, or a path inside a directory holding a
/// `HEAD` file and an `objects` directory or a `commondir` file.
fn git_shaped(p: &Path) -> bool {
    if p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("HEAD"))
    {
        return true;
    }
    p.ancestors().skip(1).any(|d| {
        d.join("HEAD").is_file() && (d.join("objects").is_dir() || d.join("commondir").is_file())
    })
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
        Protected::GitShaped => !resource.contains('*'),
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
