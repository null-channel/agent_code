//! Session worktrees: `git worktree` under the server's data directory, on
//! a new branch from a base ref.

use std::path::{Path, PathBuf};

use ac_protocol::model::WorktreeWorkspace;

use crate::checkpoint::Repo;
use crate::error::{Result, WorkspaceError};

/// Prefix of the branch name when the caller gives none.
pub const DEFAULT_BRANCH_PREFIX: &str = "agentcode/";

/// A request to create a session worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRequest {
    /// The worktree's directory name under the data directory, for example
    /// the session id. Letters, digits, `.`, `_` and `-`; not starting with
    /// `.`.
    pub name: String,
    /// The branch to create. Absent for `agentcode/<name>`.
    pub branch: Option<String>,
    /// The ref to branch from. Absent for the repository's current branch
    /// (or its `HEAD` commit when detached).
    pub base_ref: Option<String>,
}

/// One of the repository's worktrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    /// Absolute path.
    pub path: PathBuf,
    /// The commit checked out. Absent for an unborn branch.
    pub head: Option<String>,
    /// The branch checked out, without `refs/heads/`. Absent when detached.
    pub branch: Option<String>,
    /// True for the main worktree.
    pub main: bool,
    /// True when the worktree is locked.
    pub locked: bool,
    /// True when git considers it prunable (its directory is gone).
    pub prunable: bool,
}

/// What removing a worktree did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRemoval {
    /// The branch the worktree had checked out, if any.
    pub branch: Option<String>,
    /// True when the branch was deleted because it had no commits of its
    /// own (every commit on it is reachable from another branch, tag or
    /// remote-tracking ref).
    pub branch_deleted: bool,
}

fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(WorkspaceError::param(
            "workspace.name",
            format!("`{name}` is not a valid worktree directory name"),
        ))
    }
}

pub(crate) fn create(
    repo: &Repo<'_>,
    data_dir: &Path,
    req: &WorktreeRequest,
) -> Result<WorktreeWorkspace> {
    check_name(&req.name)?;
    let branch = req
        .branch
        .clone()
        .unwrap_or_else(|| format!("{DEFAULT_BRANCH_PREFIX}{}", req.name));
    if branch.starts_with('-')
        || repo
            .top_cmd()
            .args(["check-ref-format", "--branch", &branch])
            .probe()?
            .is_none()
    {
        return Err(WorkspaceError::param(
            "workspace.branch",
            format!("`{branch}` is not a valid branch name"),
        ));
    }
    let branch_ref = format!("refs/heads/{branch}");
    if repo
        .top_cmd()
        .args(["rev-parse", "--verify", "-q", &branch_ref])
        .probe()?
        .is_some()
    {
        return Err(WorkspaceError::AlreadyExists(format!(
            "the branch `{branch}` already exists"
        )));
    }
    let base_name = match &req.base_ref {
        Some(b) => b.clone(),
        None => repo
            .top_cmd()
            .args(["symbolic-ref", "-q", "--short", "HEAD"])
            .probe()?
            .unwrap_or_else(|| "HEAD".to_owned()),
    };
    let base_commit = if base_name.starts_with('-') {
        None
    } else {
        repo.top_cmd()
            .args([
                "rev-parse",
                "--verify",
                "-q",
                "--end-of-options",
                &format!("{base_name}^{{commit}}"),
            ])
            .probe()?
    };
    let Some(base_commit) = base_commit else {
        return Err(WorkspaceError::param(
            "workspace.base_ref",
            format!("`{base_name}` does not name a commit"),
        ));
    };

    std::fs::create_dir_all(data_dir)
        .map_err(|e| WorkspaceError::io("creating the worktree directory", e))?;
    let data_dir = data_dir
        .canonicalize()
        .map_err(|e| WorkspaceError::io("resolving the worktree directory", e))?;
    let path = data_dir.join(&req.name);
    if path.symlink_metadata().is_ok() {
        return Err(WorkspaceError::AlreadyExists(format!(
            "`{}` already exists",
            path.display()
        )));
    }
    repo.top_cmd()
        .args(["worktree", "add", "--no-track", "-b", &branch])
        .arg(&path)
        .arg(&base_commit)
        .output()?;
    Ok(WorktreeWorkspace {
        path: path.to_string_lossy().into_owned(),
        branch,
        base_ref: base_name,
    })
}

pub(crate) fn list(repo: &Repo<'_>) -> Result<Vec<WorktreeInfo>> {
    let out = repo
        .top_cmd()
        .args(["worktree", "list", "--porcelain", "-z"])
        .output()?;
    let mut list = Vec::new();
    let mut cur: Option<WorktreeInfo> = None;
    for tok in out.split(|b| *b == 0) {
        let tok = String::from_utf8_lossy(tok);
        if tok.is_empty() {
            if let Some(w) = cur.take() {
                list.push(w);
            }
            continue;
        }
        let (key, value) = tok.split_once(' ').unwrap_or((&tok, ""));
        if key == "worktree" {
            if let Some(w) = cur.take() {
                list.push(w);
            }
            cur = Some(WorktreeInfo {
                path: PathBuf::from(value),
                head: None,
                branch: None,
                main: list.is_empty(),
                locked: false,
                prunable: false,
            });
            continue;
        }
        let Some(w) = cur.as_mut() else { continue };
        match key {
            "HEAD" => w.head = Some(value.to_owned()),
            "branch" => {
                w.branch = Some(
                    value
                        .strip_prefix("refs/heads/")
                        .unwrap_or(value)
                        .to_owned(),
                );
            }
            "locked" => w.locked = true,
            "prunable" => w.prunable = true,
            _ => {}
        }
    }
    if let Some(w) = cur {
        list.push(w);
    }
    Ok(list)
}

/// True when every commit on `branch` is reachable from another branch, a
/// tag or a remote-tracking ref.
fn branch_has_no_own_commits(repo: &Repo<'_>, branch: &str) -> Result<bool> {
    let count = repo
        .top_cmd()
        .args([
            "rev-list",
            "--count",
            &format!("refs/heads/{branch}"),
            "--not",
            &format!("--exclude={branch}"),
            "--branches",
            "--tags",
            "--remotes",
        ])
        .text()?;
    Ok(count.trim() == "0")
}

pub(crate) fn remove(repo: &Repo<'_>, path: &Path, force: bool) -> Result<WorktreeRemoval> {
    let wanted = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let all = list(repo)?;
    let Some(wt) = all.iter().find(|w| w.path == wanted || w.path == path) else {
        return Err(WorkspaceError::WorktreeNotFound(path.to_path_buf()));
    };
    if wt.main {
        return Err(WorkspaceError::param(
            "path",
            "the main worktree cannot be removed",
        ));
    }
    if !force && wt.path.is_dir() {
        let status = crate::git::Git::new(repo.git, &wt.path)
            .args(["status", "--porcelain", "-z", "--untracked-files=normal"])
            .output()?;
        if !status.is_empty() {
            return Err(WorkspaceError::WorktreeDirty(wt.path.clone()));
        }
    }
    let mut cmd = repo.top_cmd().args(["worktree", "remove"]);
    if force {
        // Twice also removes a locked worktree.
        cmd = cmd.args(["--force", "--force"]);
    }
    cmd.arg(&wt.path).output()?;
    let mut branch_deleted = false;
    if let Some(branch) = &wt.branch
        && branch_has_no_own_commits(repo, branch)?
    {
        repo.top_cmd()
            .args(["branch", "-D", "--end-of-options", branch])
            .output()?;
        branch_deleted = true;
    }
    Ok(WorktreeRemoval {
        branch: wt.branch.clone(),
        branch_deleted,
    })
}
