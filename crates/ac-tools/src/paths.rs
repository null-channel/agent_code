//! Resolving tool paths against the workspace root.
//!
//! A path is joined to the root when relative, normalised, and then every
//! existing prefix is canonicalised, so a symlink that points out of the
//! workspace counts as outside. File tools ask permission for every path
//! and refuse a path outside the workspace unless the answer is allow.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::context::{Action, Check, Permission, PermissionAsk, RuleCheck, ToolContext};
use crate::result::ToolResult;

/// A path after resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPath {
    /// Absolute, with symlinks in its existing part followed.
    pub path: PathBuf,
    /// For display and content blocks: relative to the workspace root when
    /// inside it, absolute otherwise.
    pub display: String,
    /// True when the path is outside the workspace root.
    pub outside: bool,
}

/// Resolve `input` against `root`. Fails on an empty path, an unreadable
/// root or a symlink loop.
pub fn resolve(root: &Path, input: &str) -> Result<ResolvedPath, String> {
    if input.is_empty() {
        return Err("The path is empty.".to_owned());
    }
    let root = std::fs::canonicalize(root)
        .map_err(|e| format!("Cannot open the workspace root {}: {e}", root.display()))?;
    let joined = if Path::new(input).is_absolute() {
        PathBuf::from(input)
    } else {
        root.join(input)
    };
    let path = canonicalize_existing(&normalize(&joined))?;
    let outside = !path.starts_with(&root);
    let display = match path.strip_prefix(&root) {
        Ok(rel) if !outside => {
            let s = rel.to_string_lossy().into_owned();
            if s.is_empty() { ".".to_owned() } else { s }
        }
        _ => path.to_string_lossy().into_owned(),
    };
    Ok(ResolvedPath {
        path,
        display,
        outside,
    })
}

/// Remove `.` and resolve `..` lexically.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Most symlinks followed while resolving one path (Linux's own limit).
const MAX_LINKS: usize = 40;

/// Canonicalise the longest existing ancestor and append the rest, so
/// symlinks in the existing part are followed even for a file that does not
/// exist yet. A dangling symlink in the rest is followed too: writing
/// through it would create its target, so the target is what counts. Fails
/// on a symlink loop.
fn canonicalize_existing(path: &Path) -> Result<PathBuf, String> {
    let mut links = 0usize;
    resolve_links(path, &mut links)
}

fn resolve_links(path: &Path, links: &mut usize) -> Result<PathBuf, String> {
    let mut existing = path.to_path_buf();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut out = loop {
        if let Ok(canon) = std::fs::canonicalize(&existing) {
            break canon;
        }
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name.to_os_string());
                existing = parent.to_path_buf();
            }
            _ => break existing,
        }
    };
    for part in rest.iter().rev() {
        let candidate = out.join(part);
        let is_link = std::fs::symlink_metadata(&candidate)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if !is_link {
            out = candidate;
            continue;
        }
        *links += 1;
        if *links > MAX_LINKS {
            return Err(format!(
                "Too many levels of symbolic links at {}.",
                candidate.display()
            ));
        }
        let target = std::fs::read_link(&candidate)
            .map_err(|e| format!("Cannot read the link {}: {e}", candidate.display()))?;
        let joined = if target.is_absolute() {
            target
        } else {
            out.join(target)
        };
        out = resolve_links(&normalize(&joined), links)?;
    }
    Ok(out)
}

/// Resolve a path and ask permission for `action` on it. Returns the
/// resolved path, or an error result for the model.
pub async fn resolve_and_permit(
    cx: &dyn ToolContext,
    action: Action,
    input: &str,
    verb: &str,
) -> Result<ResolvedPath, ToolResult> {
    let resolved = resolve(cx.workspace_root(), input).map_err(ToolResult::error)?;
    let ask = PermissionAsk {
        action,
        resource: resolved.path.to_string_lossy().into_owned(),
        outside_workspace: resolved.outside,
        private_network: false,
        title: format!("{verb} {}", resolved.display),
    };
    match cx.permit(ask).await {
        Permission::Allow => Ok(resolved),
        Permission::Deny { reason } => Err(denied(&resolved, reason)),
    }
}

fn denied(resolved: &ResolvedPath, reason: Option<String>) -> ToolResult {
    let mut msg = if resolved.outside {
        format!(
            "Refused: {} is outside the workspace and access was not allowed.",
            resolved.path.display()
        )
    } else {
        format!("Permission denied for {}.", resolved.display)
    };
    if let Some(r) = reason {
        msg.push_str(&format!(" Reason: {r}"));
    }
    ToolResult::error(msg)
}

/// Which files a search or listing may reveal (names or contents): every
/// file is checked against the read rules on its own. A file the rules deny
/// is never shown. A file the rules would ask about is shown only when the
/// search root itself was one the rules asked about and a person allowed;
/// otherwise only files the rules allow without asking are shown.
#[derive(Clone)]
pub struct Visible {
    rules: Arc<dyn RuleCheck>,
    approved_root: bool,
}

impl std::fmt::Debug for Visible {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Visible")
            .field("approved_root", &self.approved_root)
            .finish_non_exhaustive()
    }
}

impl Visible {
    /// Resolves the search root, asks permission to read it, and returns it
    /// with the per-file filter.
    pub async fn permit_root(
        cx: &dyn ToolContext,
        input: &str,
        verb: &str,
    ) -> Result<(ResolvedPath, Self), ToolResult> {
        let rules = cx.rules().await;
        let root = resolve_and_permit(cx, Action::Read, input, verb).await?;
        let approved_root = rules.check(Action::Read, &root.path.to_string_lossy()) != Check::Allow;
        Ok((
            root,
            Self {
                rules,
                approved_root,
            },
        ))
    }

    /// Whether `path` (absolute, as the walker found it) may be shown.
    pub fn shows(&self, path: &Path) -> bool {
        match self.rules.check(Action::Read, &path.to_string_lossy()) {
            Check::Allow => true,
            Check::Ask => self.approved_root,
            Check::Deny => false,
        }
    }
}

/// The text for a permission denial that is not about a path.
pub fn denial_text(what: &str, reason: Option<String>) -> String {
    match reason {
        Some(r) => format!("Permission denied: {what}. Reason: {r}"),
        None => format!("Permission denied: {what}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_inside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        let r = resolve(dir.path(), "a.txt").unwrap();
        assert!(!r.outside);
        assert_eq!(r.display, "a.txt");
        let r = resolve(dir.path(), "sub/../new.txt").unwrap();
        assert!(!r.outside);
        assert_eq!(r.display, "new.txt");
    }

    #[test]
    fn dotdot_escape_is_outside() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolve(dir.path(), "../x").unwrap();
        assert!(r.outside);
        let r = resolve(dir.path(), "/etc/passwd").unwrap();
        assert!(r.outside);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_outside() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), dir.path().join("link")).unwrap();
        let r = resolve(dir.path(), "link/new.txt").unwrap();
        assert!(r.outside, "{r:?}");
    }

    #[test]
    fn empty_path_fails() {
        let dir = tempfile::tempdir().unwrap();
        assert!(resolve(dir.path(), "").is_err());
    }
}
