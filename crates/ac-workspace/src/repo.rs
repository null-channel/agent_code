//! Finding the git repository behind a workspace root, and naming the hidden
//! checkpoint refs.

use std::path::{Path, PathBuf};

use ac_protocol::{SessionId, TurnId};

use crate::error::{GitError, Result, WorkspaceError};
use crate::git::{Git, GitConfig};

/// Where hidden checkpoint refs live. Not under `refs/heads`, `refs/tags`,
/// `refs/remotes` or `refs/notes`, so no branch, tag or note shows them, and
/// they are written with `core.logAllRefUpdates=false` so they get no reflog.
pub const CHECKPOINT_REF_ROOT: &str = "refs/agentcode/checkpoints";

/// The git repository a workspace root belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    /// The top level of the working tree (the worktree, for a linked one).
    pub toplevel: PathBuf,
    /// This working tree's git directory (holds its index and `HEAD`).
    pub git_dir: PathBuf,
    /// The directory shared by all worktrees (objects, refs).
    pub common_dir: PathBuf,
    /// The workspace root relative to `toplevel`, with a trailing `/`, or
    /// empty when the root is the top level.
    pub prefix: String,
}

/// The outcome of looking for a repository.
pub(crate) enum Discovery {
    Repo(RepoInfo),
    /// Not usable for checkpoints, and why.
    Unavailable(String),
}

/// Looks for the repository behind `root`. Git older than
/// [`crate::MIN_GIT_VERSION`] makes checkpoints unavailable with a reason
/// that names the minimum version.
pub(crate) fn discover(git: &GitConfig, root: &Path) -> Discovery {
    if let Err(reason) = crate::git::check_version(git) {
        return Discovery::Unavailable(reason);
    }
    let out = Git::new(git, root)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
            "--path-format=relative",
            "--show-prefix",
        ])
        .output();
    let out = match out {
        Ok(out) => out,
        Err(GitError::Spawn { program, source }) => {
            return Discovery::Unavailable(format!("git could not be run ({program}: {source})"));
        }
        Err(GitError::Failed { stderr, .. }) => {
            let reason = if stderr.contains("not a git repository") {
                "the project is not a git repository".to_owned()
            } else {
                format!("git cannot use this directory: {stderr}")
            };
            return Discovery::Unavailable(reason);
        }
        Err(e) => return Discovery::Unavailable(e.to_string()),
    };
    let text = String::from_utf8_lossy(&out);
    let mut lines = text.lines();
    let (Some(top), Some(git_dir), Some(common)) = (lines.next(), lines.next(), lines.next())
    else {
        return Discovery::Unavailable(
            "the directory is not inside a git working tree (a bare repository?)".to_owned(),
        );
    };
    let prefix = lines.next().unwrap_or("").to_owned();
    Discovery::Repo(RepoInfo {
        toplevel: PathBuf::from(top),
        git_dir: PathBuf::from(git_dir),
        common_dir: PathBuf::from(common),
        prefix,
    })
}

/// Checks that an id can be used as one component of a ref name. Server ids
/// are a prefix and lowercase hex, so this only rejects foreign values.
fn ref_component(field: &str, id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(WorkspaceError::param(
            field,
            format!("`{id}` cannot be used in a checkpoint ref"),
        ))
    }
}

/// `refs/agentcode/checkpoints/<session>/`
pub(crate) fn session_ref_dir(session: &SessionId) -> Result<String> {
    ref_component("session_id", session.as_str())?;
    Ok(format!("{CHECKPOINT_REF_ROOT}/{}/", session.as_str()))
}

/// The ref for the checkpoint before the session's first turn.
pub(crate) fn start_ref(session: &SessionId) -> Result<String> {
    Ok(format!("{}start", session_ref_dir(session)?))
}

/// The ref for one side of a turn.
pub(crate) fn turn_ref(session: &SessionId, turn: &TurnId, side: &str) -> Result<String> {
    ref_component("turn_id", turn.as_str())?;
    Ok(format!(
        "{}{}/{side}",
        session_ref_dir(session)?,
        turn.as_str()
    ))
}

/// The ref by which a session holds a checkpoint another session took (or
/// shared with it): `refs/agentcode/checkpoints/<session>/shared/<commit>`.
/// `commit` is a full commit id.
pub(crate) fn shared_ref(session: &SessionId, commit: &str) -> Result<String> {
    Ok(format!("{}shared/{commit}", session_ref_dir(session)?))
}

/// `refs/agentcode/checkpoints/<session>/safety/`
pub(crate) fn safety_ref_dir(session: &SessionId) -> Result<String> {
    Ok(format!("{}safety/", session_ref_dir(session)?))
}

/// The ref for the safety snapshot a revert takes first.
pub(crate) fn safety_ref(session: &SessionId, stamp: u128) -> Result<String> {
    Ok(format!("{}{stamp:032}", safety_ref_dir(session)?))
}

impl crate::checkpoint::Repo<'_> {
    /// The local remote-tracking branch named by origin/HEAD and its tip.
    /// Resolve the full ref so a similarly named local branch cannot shadow it.
    pub(crate) fn origin_default(&self) -> Result<Option<(String, String)>> {
        let Some(target) = self
            .top_cmd()
            .no_filters()
            .args(["symbolic-ref", "-q", "refs/remotes/origin/HEAD"])
            .probe()?
            .filter(|name| name.starts_with("refs/remotes/origin/"))
        else {
            return Ok(None);
        };
        Ok(self
            .ref_commit(&target)?
            .map(|id| (target.trim_start_matches("refs/remotes/").to_owned(), id)))
    }
}
