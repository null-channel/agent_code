//! Resolving client paths against an allowed root.
//!
//! A path is first normalised lexically (`.` dropped, `..` popped; popping
//! past the root is an escape). The result is then canonicalised, following
//! symbolic links, and must still lie under the canonical root.
//!
//! Nothing inside a `.git` directory or file is reachable, at the root or
//! nested (a submodule, a nested repository, a linked worktree's `.git`
//! file), named directly or through a symbolic link: git's own files can
//! hold credentials (remote URLs with tokens in `.git/config`).

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use crate::error::{Result, WorkspaceError};

/// A path relative to the root with no `.`, `..` or empty components. Its
/// string form uses `/` and is what responses report.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct RelPath {
    parts: Vec<String>,
}

impl RelPath {
    pub(crate) fn is_root(&self) -> bool {
        self.parts.is_empty()
    }

    pub(crate) fn as_string(&self) -> String {
        self.parts.join("/")
    }

    pub(crate) fn join_name(&self, name: &str) -> String {
        if self.parts.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.as_string())
        }
    }

    pub(crate) fn to_path(&self, root: &Path) -> PathBuf {
        let mut p = root.to_path_buf();
        p.extend(&self.parts);
        p
    }
}

/// True for a path component naming git's own directory. Compared without
/// case, since case-insensitive file systems resolve `.GIT` to `.git`.
pub(crate) fn is_git_dir_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(".git")
}

fn in_git_dir(field: &str, raw: &str) -> WorkspaceError {
    WorkspaceError::PathInGitDir {
        field: field.to_owned(),
        path: raw.to_owned(),
    }
}

/// Normalises `raw` (relative to `root`, or absolute and inside `root`).
/// A path inside a `.git` directory is refused.
pub(crate) fn normalize(root: &Path, field: &str, raw: &str) -> Result<RelPath> {
    let escapes = || WorkspaceError::PathEscapes {
        field: field.to_owned(),
        path: raw.to_owned(),
    };
    if raw.contains('\0') {
        return Err(WorkspaceError::param(field, "the path contains a NUL byte"));
    }
    let given = Path::new(raw);
    let rel = if given.is_absolute() {
        given.strip_prefix(root).map_err(|_| escapes())?
    } else {
        given
    };
    let mut parts: Vec<String> = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(
                s.to_str()
                    .ok_or_else(|| WorkspaceError::param(field, "the path is not valid UTF-8"))?
                    .to_owned(),
            ),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop().ok_or_else(escapes)?;
            }
            Component::RootDir | Component::Prefix(_) => return Err(escapes()),
        }
    }
    if parts.iter().any(|p| is_git_dir_name(p)) {
        return Err(in_git_dir(field, raw));
    }
    Ok(RelPath { parts })
}

/// Normalises `raw` and resolves it to an existing path whose real location
/// is under `root` (which must itself be canonical).
pub(crate) fn resolve_existing(root: &Path, field: &str, raw: &str) -> Result<(RelPath, PathBuf)> {
    let rel = normalize(root, field, raw)?;
    let full = rel.to_path(root);
    let escapes = || WorkspaceError::PathEscapes {
        field: field.to_owned(),
        path: raw.to_owned(),
    };
    let real = match full.canonicalize() {
        Ok(real) => real,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // Say "escapes" rather than "not found" when the part that does
            // exist already leads outside, so nothing about the outside leaks.
            return Err(if deepest_existing_escapes(root, &full) {
                escapes()
            } else {
                WorkspaceError::PathNotFound {
                    field: field.to_owned(),
                    path: raw.to_owned(),
                }
            });
        }
        Err(e) => return Err(WorkspaceError::io(format!("resolving `{raw}`"), e)),
    };
    let Ok(inside) = real.strip_prefix(root) else {
        return Err(escapes());
    };
    // A symbolic link inside the root may lead into a `.git` directory.
    if inside
        .components()
        .any(|c| is_git_dir_name(&c.as_os_str().to_string_lossy()))
    {
        return Err(in_git_dir(field, raw));
    }
    Ok((rel, real))
}

/// True when the longest existing prefix of `full` resolves outside `root`.
fn deepest_existing_escapes(root: &Path, full: &Path) -> bool {
    let mut cur = full.parent();
    while let Some(p) = cur {
        if let Ok(real) = p.canonicalize() {
            return !real.starts_with(root);
        }
        cur = p.parent();
    }
    false
}

/// Normalises a list of paths, for pathspecs (`workspace/diff`,
/// `workspace/revert`). They need not exist.
pub(crate) fn normalize_all(root: &Path, field: &str, raw: &[String]) -> Result<Vec<String>> {
    raw.iter()
        .map(|p| {
            let rel = normalize(root, field, p)?;
            Ok(if rel.is_root() {
                ".".to_owned()
            } else {
                rel.as_string()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_detects_lexical_escapes() {
        let root = Path::new("/r");
        assert_eq!(
            normalize(root, "path", "a/./b/../c").unwrap().as_string(),
            "a/c"
        );
        assert!(normalize(root, "path", "").unwrap().is_root());
        assert_eq!(
            normalize(root, "path", "/r/x/y").unwrap().as_string(),
            "x/y"
        );
        for bad in ["..", "a/../..", "/etc/passwd", "/rr/x"] {
            let e = normalize(root, "path", bad).unwrap_err();
            assert!(matches!(e, WorkspaceError::PathEscapes { .. }), "{bad}");
        }
        for bad in [
            ".git",
            ".git/config",
            "sub/.git",
            "a/.GIT/x",
            "/r/.git",
            "x/../.git",
        ] {
            let e = normalize(root, "path", bad).unwrap_err();
            assert!(matches!(e, WorkspaceError::PathInGitDir { .. }), "{bad}");
        }
        assert!(normalize(root, "path", ".github/x").is_ok());
        assert!(normalize(root, "path", ".git/..").unwrap().is_root());
    }
}
