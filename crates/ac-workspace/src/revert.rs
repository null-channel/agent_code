//! Revert: restore the working tree to a checkpoint.
//!
//! Before touching anything the revert checks that it would lose nothing a
//! checkpoint does not hold, then stores a safety snapshot of the current
//! state (so the revert itself can be undone), then removes files created
//! since the checkpoint and writes back, through `git checkout-index` and a
//! temporary index, the files that differ. The user's index and branch are
//! not touched.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ac_protocol::SessionId;

use crate::checkpoint::{Checkpoint, Point, Repo};
use crate::diff::{self, RawEntry};
use crate::error::{Result, RevertBlock, WorkspaceError};
use crate::repo;

const GITLINK: &str = "160000";
const MISSING: &str = "000000";

/// What a revert did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevertOutcome {
    /// Files restored, created or removed, relative to the workspace root,
    /// sorted.
    pub files: Vec<String>,
    /// The snapshot taken just before the revert, which holds everything
    /// the revert overwrote or removed. Absent when nothing differed.
    pub safety: Option<Checkpoint>,
}

/// Refuses while git is in the middle of an operation whose state no
/// checkpoint can hold.
fn check_git_state(repo: &Repo<'_>) -> Result<()> {
    let g = &repo.info.git_dir;
    let ops = [
        ("MERGE_HEAD", "merge"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase or `git am`"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ];
    for (file, what) in ops {
        if g.join(file).exists() {
            return Err(WorkspaceError::RevertBlocked(
                RevertBlock::OperationInProgress(what.to_owned()),
            ));
        }
    }
    let unmerged = repo.top_cmd().args(["ls-files", "-u", "-z"]).output()?;
    if let Some(first) = unmerged.split(|b| *b == 0).find(|r| !r.is_empty()) {
        let text = String::from_utf8_lossy(first);
        let path = text.split_once('\t').map_or(&*text, |(_, p)| p).to_owned();
        return Err(WorkspaceError::RevertBlocked(RevertBlock::UnmergedPaths(
            path,
        )));
    }
    Ok(())
}

/// True when every non-directory under `dir` is in `removing`.
fn only_removed_inside(root: &Path, dir: &Path, removing: &BTreeSet<String>) -> Result<bool> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| WorkspaceError::io("inspecting a directory", e))?;
    for entry in entries {
        let entry = entry.map_err(|e| WorkspaceError::io("inspecting a directory", e))?;
        let path = entry.path();
        let ft = entry
            .file_type()
            .map_err(|e| WorkspaceError::io("inspecting a directory", e))?;
        if ft.is_dir() {
            if !only_removed_inside(root, &path, removing)? {
                return Ok(false);
            }
        } else {
            let rel = rel_string(root, &path);
            if !removing.contains(&rel) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn rel_string(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Checks that writing `path` destroys nothing outside the snapshot.
/// `in_now` is whether the current snapshot holds `path`.
fn check_restore_target(
    root: &Path,
    path: &str,
    in_now: bool,
    removing: &BTreeSet<String>,
) -> Result<()> {
    let blocked = |blocker: String| {
        Err(WorkspaceError::RevertBlocked(
            RevertBlock::IgnoredInTheWay {
                path: path.to_owned(),
                blocker,
            },
        ))
    };
    // Every ancestor must be a directory, or a file the revert removes.
    let parts: Vec<&str> = path.split('/').collect();
    for i in 1..parts.len() {
        let ancestor = parts[..i].join("/");
        if let Ok(m) = root.join(&ancestor).symlink_metadata()
            && !m.is_dir()
            && !removing.contains(&ancestor)
        {
            return blocked(ancestor);
        }
    }
    let full = root.join(path);
    match full.symlink_metadata() {
        Err(_) => Ok(()),
        Ok(m) if m.is_dir() => {
            if only_removed_inside(root, &full, removing)? {
                Ok(())
            } else {
                blocked(path.to_owned())
            }
        }
        // A file the snapshot holds can be overwritten; one it does not
        // hold is ignored, and would be lost.
        Ok(_) if in_now => Ok(()),
        Ok(_) => blocked(path.to_owned()),
    }
}

/// Removes now-empty directories from `dir` up to (not including) `root`.
fn prune_empty_dirs(root: &Path, mut dir: &Path) {
    while dir != root && dir.starts_with(root) {
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
        match dir.parent() {
            Some(p) => dir = p,
            None => break,
        }
    }
}

pub(crate) fn revert(
    repo: &Repo<'_>,
    session: &SessionId,
    target: &Point,
    paths: Option<&[String]>,
) -> Result<RevertOutcome> {
    check_git_state(repo)?;
    let target_tree = repo.tree_of(session, target)?;
    let now_tree = repo.snapshot_tree()?;
    let entries: Vec<RawEntry> = diff::raw_entries(repo, &target_tree, &now_tree, paths)?;
    if entries.is_empty() {
        return Ok(RevertOutcome {
            files: Vec::new(),
            safety: None,
        });
    }
    if let Some(e) = entries
        .iter()
        .find(|e| e.old_mode == GITLINK || e.new_mode == GITLINK)
    {
        return Err(WorkspaceError::RevertBlocked(RevertBlock::Submodule(
            e.src.clone(),
        )));
    }
    let removing: BTreeSet<String> = entries
        .iter()
        .filter(|e| e.old_mode == MISSING)
        .map(|e| e.src.clone())
        .collect();
    let restoring: Vec<&RawEntry> = entries.iter().filter(|e| e.old_mode != MISSING).collect();
    let root = repo.root;
    for e in &restoring {
        check_restore_target(root, &e.src, e.new_mode != MISSING, &removing)?;
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let safety_ref = repo::safety_ref(session, stamp)?;
    let message = format!(
        "agentcode safety snapshot before revert\n\nsession {}\nreverting to {}\n",
        session.as_str(),
        target.label()
    );
    let safety = repo.snapshot_to_ref(&safety_ref, &message)?;

    // From here on the working tree changes. If anything fails, the error
    // names the safety snapshot so the caller can put everything back with
    // `restore_safety`.
    if let Err(source) = apply(repo, &target_tree, &removing, &restoring) {
        return Err(WorkspaceError::RevertIncomplete {
            safety,
            source: Box::new(source),
        });
    }

    let mut files: Vec<String> = entries.iter().map(|e| e.src.clone()).collect();
    files.sort();
    files.dedup();
    Ok(RevertOutcome {
        files,
        safety: Some(safety),
    })
}

/// Removes the files created since the target and writes back the ones that
/// differ.
fn apply(
    repo: &Repo<'_>,
    target_tree: &str,
    removing: &BTreeSet<String>,
    restoring: &[&RawEntry],
) -> Result<()> {
    let root = repo.root;
    for path in removing {
        let full = root.join(path);
        match std::fs::remove_file(&full) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(WorkspaceError::io(format!("removing `{path}`"), e)),
        }
        if let Some(parent) = full.parent() {
            prune_empty_dirs(root, parent);
        }
    }

    if !restoring.is_empty() {
        let dir = tempfile::Builder::new()
            .prefix("agentcode-index-")
            .tempdir()
            .map_err(|e| WorkspaceError::io("creating a temporary index", e))?;
        let index = dir.path().join("index");
        repo.top_cmd()
            .index(&index)
            .args(["read-tree", target_tree])
            .output()?;
        let mut list = Vec::new();
        for e in restoring {
            list.extend_from_slice(e.src.as_bytes());
            list.push(0);
        }
        // Paths are relative to the workspace root, which is the command's
        // working directory.
        repo.cmd()
            .index(&index)
            .args(["checkout-index", "-f", "-z", "--stdin"])
            .stdin(list)
            .output()?;
    }

    Ok(())
}

/// Puts the working tree back to a safety snapshot of `session`, after a
/// revert that went wrong or to undo one. Takes a new safety snapshot first,
/// like any revert.
pub(crate) fn restore_safety(
    repo: &Repo<'_>,
    session: &SessionId,
    safety_ref: &str,
) -> Result<RevertOutcome> {
    let prefix = repo::safety_ref_dir(session)?;
    let suffix = safety_ref.strip_prefix(&prefix).unwrap_or_default();
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return Err(WorkspaceError::param(
            "safety",
            format!("`{safety_ref}` is not a safety snapshot of this session"),
        ));
    }
    let commit = repo
        .top_cmd()
        .args([
            "rev-parse",
            "--verify",
            "-q",
            "--end-of-options",
            &format!("{safety_ref}^{{commit}}"),
        ])
        .probe()?
        .ok_or_else(|| WorkspaceError::CheckpointNotFound {
            point: safety_ref.to_owned(),
        })?;
    revert(repo, session, &Point::Checkpoint(commit), None)
}
