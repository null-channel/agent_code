//! Session worktrees: `git worktree` under the server's data directory, on
//! a new branch from a base ref.
//!
//! Removal only touches what this service made: the worktree must lie under
//! the data directory the caller gives, and its branch is deleted only when
//! the worktree's administrative directory records that this service created
//! it (the [`CREATED_BRANCH_MARKER`] file, written by [`create`]) and the
//! branch has no commits of its own.

use std::path::{Component, Path, PathBuf};

use ac_protocol::model::WorktreeWorkspace;

use crate::checkpoint::Repo;
use crate::error::{Result, WorkspaceError};

/// Prefix of the branch name when the caller gives none.
pub const DEFAULT_BRANCH_PREFIX: &str = "agentcode/";

/// The file in a worktree's administrative directory
/// (`<common dir>/worktrees/<id>/`) that names the branch this service
/// created for it. Git removes the directory with the worktree.
pub const CREATED_BRANCH_MARKER: &str = "agentcode-created-branch";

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

/// What removing a worktree did. The worktree itself is gone whenever this
/// is returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRemoval {
    /// The branch the worktree had checked out, if any.
    pub branch: Option<String>,
    /// True when the branch was deleted: this service created it and it had
    /// no commits of its own (every commit on it is reachable from another
    /// branch, tag or remote-tracking ref).
    pub branch_deleted: bool,
    /// Why the branch could not be deleted, when deleting it was attempted
    /// and failed. The worktree removal itself succeeded.
    pub branch_error: Option<String>,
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

/// Creates the worktree. With `start`, a tree id, its files are then made
/// that tree's instead of the base commit's (see [`start_files_at`]).
pub(crate) fn create(
    repo: &Repo<'_>,
    data_dir: &Path,
    req: &WorktreeRequest,
    start: Option<&str>,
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
    let set_up = mark_created_branch(repo, &path, &branch)
        .and_then(|()| start.map_or(Ok(()), |tree| start_files_at(repo, &path, tree)));
    if let Err(e) = set_up {
        // Without the record the branch would never be cleaned up, and a
        // worktree without the files asked for is not what was asked; undo.
        let _ = repo
            .top_cmd()
            .args(["worktree", "remove", "--force", "--force"])
            .arg(&path)
            .output();
        let _ = repo
            .top_cmd()
            .args(["branch", "-D", "--end-of-options", &branch])
            .output();
        return Err(e);
    }
    Ok(WorktreeWorkspace {
        path: path.to_string_lossy().into_owned(),
        branch,
        base_ref: base_name,
    })
}

/// Makes the files of the freshly created worktree at `path` those of
/// `tree` (a checkpoint's): files are written, changed and removed as a
/// checkout from the base commit to `tree` would, and the index is then put
/// back to the base commit, so the worktree's branch and index are unchanged
/// and the difference shows as uncommitted changes and untracked files, as
/// in the working tree the checkpoint was taken from.
fn start_files_at(repo: &Repo<'_>, path: &Path, tree: &str) -> Result<()> {
    let git = || crate::git::Git::new(repo.git, path);
    git()
        .args(["read-tree", "-m", "-u", "HEAD", tree])
        .output()?;
    git().args(["read-tree", "HEAD"]).output()?;
    // `read-tree` dropped the stat data; record it again so later commands
    // need not hash every file. The exit status only reports that some files
    // differ from the index, which they are meant to.
    let _ = git().args(["update-index", "-q", "--refresh"]).output();
    Ok(())
}

/// Records in the new worktree's administrative directory that this service
/// created `branch`.
fn mark_created_branch(repo: &Repo<'_>, path: &Path, branch: &str) -> Result<()> {
    let admin = crate::git::Git::new(repo.git, path)
        .args(["rev-parse", "--path-format=absolute", "--git-dir"])
        .text()?;
    std::fs::write(Path::new(&admin).join(CREATED_BRANCH_MARKER), branch)
        .map_err(|e| WorkspaceError::io("recording the worktree's branch", e))
}

/// The branch this service recorded creating for the worktree at `path`.
/// Found through each administrative directory's `gitdir` file, which names
/// the worktree's `.git` file, so it works when the worktree's directory is
/// already gone.
fn created_branch(repo: &Repo<'_>, path: &Path) -> Option<String> {
    let entries = std::fs::read_dir(repo.info.common_dir.join("worktrees")).ok()?;
    for entry in entries.flatten() {
        let admin = entry.path();
        let Ok(gitdir) = std::fs::read_to_string(admin.join("gitdir")) else {
            continue;
        };
        let dot_git = PathBuf::from(gitdir.trim_end());
        let Some(dir) = dot_git.parent() else {
            continue;
        };
        let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        if dir == path {
            return std::fs::read_to_string(admin.join(CREATED_BRANCH_MARKER)).ok();
        }
    }
    None
}

/// True when `path` lies strictly under `data_dir` (both as given and as
/// resolved, so a symbolic link cannot carry it out).
fn under_data_dir(data_dir: &Path, path: &Path) -> bool {
    let Ok(base) = data_dir.canonicalize() else {
        return false;
    };
    match path.canonicalize() {
        Ok(real) => real != base && real.starts_with(&base),
        // A worktree whose directory is gone can still be pruned; judge its
        // path as written.
        Err(_) => {
            path.is_absolute()
                && !path
                    .components()
                    .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
                && [data_dir, base.as_path()]
                    .iter()
                    .any(|d| path != *d && path.starts_with(d))
        }
    }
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

pub(crate) fn remove(
    repo: &Repo<'_>,
    data_dir: &Path,
    path: &Path,
    force: bool,
) -> Result<WorktreeRemoval> {
    let outside = || WorkspaceError::WorktreeOutsideDataDir {
        path: path.to_path_buf(),
        data_dir: data_dir.to_path_buf(),
    };
    if !under_data_dir(data_dir, path) {
        return Err(outside());
    }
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
    if !under_data_dir(data_dir, &wt.path) {
        return Err(outside());
    }
    if !force && wt.path.is_dir() {
        let status = crate::git::Git::new(repo.git, &wt.path)
            .args(["status", "--porcelain", "-z", "--untracked-files=normal"])
            .output()?;
        if !status.is_empty() {
            return Err(WorkspaceError::WorktreeDirty(wt.path.clone()));
        }
    }
    // Read before removing: git deletes the record with the worktree.
    let created = created_branch(repo, &wt.path);
    let mut cmd = repo.top_cmd().args(["worktree", "remove"]);
    if force {
        // Twice also removes a locked worktree.
        cmd = cmd.args(["--force", "--force"]);
    }
    cmd.arg(&wt.path).output()?;
    let mut removal = WorktreeRemoval {
        branch: wt.branch.clone(),
        branch_deleted: false,
        branch_error: None,
    };
    let Some(branch) = wt
        .branch
        .as_deref()
        .filter(|b| created.as_deref() == Some(*b))
    else {
        return Ok(removal);
    };
    let deleted = branch_has_no_own_commits(repo, branch).and_then(|unshared| {
        if unshared {
            repo.top_cmd()
                .args(["branch", "-D", "--end-of-options", branch])
                .output()?;
        }
        Ok(unshared)
    });
    match deleted {
        Ok(d) => removal.branch_deleted = d,
        Err(e) => removal.branch_error = Some(e.to_string()),
    }
    Ok(removal)
}
