//! Checkpoints: snapshots of the working tree as commits behind hidden refs.
//!
//! A snapshot is a tree written from a temporary index (see `snapshot.rs`):
//! every tracked file plus every untracked file that is not ignored. The
//! user's index, branch, stash and working tree are never written. The commit has no
//! parent and is held by a ref under [`CHECKPOINT_REF_ROOT`], written without
//! a reflog.

use std::path::Path;

use ac_protocol::methods::DiffPoint;
use ac_protocol::{SessionId, TurnId};

use crate::error::{Result, WorkspaceError};
use crate::git::{Git, GitConfig};
use crate::repo::{self, CHECKPOINT_REF_ROOT, RepoInfo};

/// Which side of a turn a checkpoint is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// Taken when the turn started.
    Before,
    /// Taken when the turn ended.
    After,
}

impl Side {
    fn as_str(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
        }
    }
}

/// A point in a session's history, resolved to concrete checkpoint
/// semantics. The protocol's [`DiffPoint`] means different things by method;
/// the constructors below apply those rules.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Point {
    /// The checkpoint before the session's first turn.
    Start,
    /// The working tree as it is now.
    Now,
    /// The checkpoint taken before a turn.
    Before(TurnId),
    /// The checkpoint taken after a turn.
    After(TurnId),
    /// A checkpoint by id (a commit id, as in `Turn.checkpoint`).
    Checkpoint(String),
}

impl Point {
    /// `workspace/diff`'s `from`: absent is `start`, a turn is the state
    /// before it.
    pub fn diff_from(p: Option<&DiffPoint>) -> Self {
        match p {
            None | Some(DiffPoint::Start) => Self::Start,
            Some(DiffPoint::Now) => Self::Now,
            Some(DiffPoint::Turn(t)) => Self::Before(t.clone()),
        }
    }

    /// `workspace/diff`'s `to`: absent is `now`, a turn is the state after
    /// it.
    pub fn diff_to(p: Option<&DiffPoint>) -> Self {
        match p {
            None | Some(DiffPoint::Now) => Self::Now,
            Some(DiffPoint::Start) => Self::Start,
            Some(DiffPoint::Turn(t)) => Self::After(t.clone()),
        }
    }

    /// `fs/read`'s `at`: absent is `now`, a turn is the state after it.
    pub fn read_at(p: Option<&DiffPoint>) -> Self {
        Self::diff_to(p)
    }

    /// The name used in errors.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Start => "start".to_owned(),
            Self::Now => "now".to_owned(),
            Self::Before(t) | Self::After(t) => t.as_str().to_owned(),
            Self::Checkpoint(c) => c.clone(),
        }
    }
}

/// A checkpoint that was taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    /// The checkpoint id: the commit id. Store it in `Turn.checkpoint`.
    pub id: String,
    /// The hidden ref that holds it.
    pub git_ref: String,
}

/// Git operations on one repository, run from the workspace root.
pub(crate) struct Repo<'a> {
    pub(crate) git: &'a GitConfig,
    pub(crate) info: &'a RepoInfo,
    pub(crate) root: &'a Path,
}

impl<'a> Repo<'a> {
    /// A git command run in the workspace root.
    pub(crate) fn cmd(&self) -> Git<'a> {
        Git::new(self.git, self.root)
    }

    /// A git command run at the top level of the working tree.
    pub(crate) fn top_cmd(&self) -> Git<'a> {
        Git::new(self.git, &self.info.toplevel)
    }

    pub(crate) fn head_commit(&self) -> Result<Option<String>> {
        Ok(self
            .top_cmd()
            .no_filters()
            .args(["rev-parse", "--verify", "-q", "HEAD^{commit}"])
            .probe()?)
    }

    /// Commits a tree as a parentless checkpoint commit.
    fn commit_tree(&self, tree: &str, message: &str) -> Result<String> {
        Ok(self
            .top_cmd()
            .no_filters()
            .env("GIT_AUTHOR_NAME", "agentcode")
            .env("GIT_AUTHOR_EMAIL", "agentcode@localhost")
            .env("GIT_COMMITTER_NAME", "agentcode")
            .env("GIT_COMMITTER_EMAIL", "agentcode@localhost")
            .args(["commit-tree", "--no-gpg-sign", "-m", message, tree])
            .text()?)
    }

    /// Runs `update-ref --stdin` with reflogs off.
    pub(crate) fn update_refs(&self, script: String) -> Result<()> {
        self.top_cmd()
            .no_filters()
            .args(["-c", "core.logAllRefUpdates=false", "update-ref", "--stdin"])
            .stdin(script.into_bytes())
            .output()?;
        Ok(())
    }

    /// Snapshots the working tree and stores it under `git_ref`.
    pub(crate) fn snapshot_to_ref(&self, git_ref: &str, message: &str) -> Result<Checkpoint> {
        let tree = self.snapshot_tree()?;
        let id = self.commit_tree(&tree, message)?;
        self.update_refs(format!("update {git_ref} {id}\n"))?;
        Ok(Checkpoint {
            id,
            git_ref: git_ref.to_owned(),
        })
    }

    /// Takes the checkpoint on one side of a turn. A `before` checkpoint also
    /// becomes the session's `start` if it has none yet.
    pub(crate) fn checkpoint(
        &self,
        session: &SessionId,
        turn: &TurnId,
        side: Side,
    ) -> Result<Checkpoint> {
        let git_ref = repo::turn_ref(session, turn, side.as_str())?;
        let message = format!(
            "agentcode checkpoint\n\nsession {}\nturn {}\nposition {}\n",
            session.as_str(),
            turn.as_str(),
            side.as_str()
        );
        let message = message + &self.checkout_note()?;
        let cp = self.snapshot_to_ref(&git_ref, &message)?;
        if side == Side::Before {
            let start = repo::start_ref(session)?;
            if self.ref_commit(&start)?.is_none() {
                self.update_refs(format!("create {start} {}\n", cp.id))?;
            }
        }
        Ok(cp)
    }

    fn resolve(&self, rev: &str) -> Result<Option<String>> {
        Ok(self
            .top_cmd()
            .no_filters()
            .args(["rev-parse", "--verify", "-q", "--end-of-options", rev])
            .probe()?)
    }

    pub(crate) fn ref_commit(&self, git_ref: &str) -> Result<Option<String>> {
        self.resolve(&format!("{git_ref}^{{commit}}"))
    }

    /// Resolves a stored point in one git call. Always peel to a commit
    /// first, so a bare tree id cannot be used as a checkpoint.
    fn resolve_point(&self, session: &SessionId, point: &Point, suffix: &str) -> Result<String> {
        let git_ref = match point {
            Point::Start => repo::start_ref(session)?,
            Point::Before(t) => repo::turn_ref(session, t, Side::Before.as_str())?,
            Point::After(t) => repo::turn_ref(session, t, Side::After.as_str())?,
            Point::Checkpoint(id) => {
                // A full object id only: git reads a shorter run of hex
                // digits as a ref name first, if a ref of that name exists.
                if !is_full_object_id(id) {
                    return Err(WorkspaceError::CheckpointNotFound { point: id.clone() });
                }
                id.clone()
            }
            Point::Now => {
                return Err(WorkspaceError::CheckpointNotFound {
                    point: "now".to_owned(),
                });
            }
        };
        self.resolve(&format!("{git_ref}^{{commit}}{suffix}"))?
            .ok_or_else(|| WorkspaceError::CheckpointNotFound {
                point: point.label(),
            })
    }

    /// The commit id behind a stored point. `Now` has none.
    pub(crate) fn commit_of(&self, session: &SessionId, point: &Point) -> Result<String> {
        self.resolve_point(session, point, "")
    }

    /// The tree id at a point. `Now` snapshots the working tree without
    /// storing a ref.
    pub(crate) fn tree_of(&self, session: &SessionId, point: &Point) -> Result<String> {
        if *point == Point::Now {
            return self.snapshot_tree();
        }
        self.resolve_point(session, point, "^{tree}")
    }

    /// Every hidden ref of a session.
    pub(crate) fn session_refs(&self, session: &SessionId) -> Result<Vec<String>> {
        let dir = repo::session_ref_dir(session)?;
        let out = self
            .top_cmd()
            .args(["for-each-ref", "--format=%(refname)", &dir])
            .text()?;
        Ok(out.lines().map(str::to_owned).collect())
    }

    /// Deletes every hidden ref of a session. The commits become garbage for
    /// git's normal collection.
    pub(crate) fn delete_session(&self, session: &SessionId) -> Result<usize> {
        let refs = self.session_refs(session)?;
        if refs.is_empty() {
            return Ok(0);
        }
        let script: String = refs.iter().map(|r| format!("delete {r}\n")).collect();
        self.update_refs(script)?;
        Ok(refs.len())
    }
}

/// True for a full SHA-1 or SHA-256 object id in hexadecimal.
pub(crate) fn is_full_object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// True when `git_ref` is one of this crate's hidden refs.
pub fn is_checkpoint_ref(git_ref: &str) -> bool {
    git_ref.starts_with(CHECKPOINT_REF_ROOT)
}
