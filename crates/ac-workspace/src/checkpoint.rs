//! Checkpoints: snapshots of the working tree as commits behind hidden refs.
//!
//! A snapshot is built in a temporary index file, seeded from a copy of the
//! user's index (for its stat cache) or from `HEAD`, then `git add -A`: every
//! tracked file plus every untracked file that is not ignored. The user's
//! index, branch, stash and working tree are never written. The commit has no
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

    fn head_commit(&self) -> Result<Option<String>> {
        Ok(self
            .top_cmd()
            .args(["rev-parse", "--verify", "-q", "HEAD^{commit}"])
            .probe()?)
    }

    /// Writes the working tree (tracked plus untracked, not ignored) as a
    /// tree object and returns its id. Touches nothing but the object store.
    pub(crate) fn snapshot_tree(&self) -> Result<String> {
        let dir = tempfile::Builder::new()
            .prefix("agentcode-index-")
            .tempdir()
            .map_err(|e| WorkspaceError::io("creating a temporary index", e))?;
        let index = dir.path().join("index");
        let user_index = self.info.git_dir.join("index");
        if user_index.is_file() && std::fs::copy(&user_index, &index).is_ok() {
            match self.snapshot_into(&index, true) {
                Ok(tree) => return Ok(tree),
                Err(_) => {
                    // The copy may carry extensions this path cannot use;
                    // start again from HEAD.
                    let _ = std::fs::remove_file(&index);
                }
            }
        }
        self.snapshot_into(&index, false)
    }

    fn snapshot_into(&self, index: &Path, copied: bool) -> Result<String> {
        let base = || {
            self.top_cmd().index(index).args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.splitIndex=false",
            ])
        };
        if copied {
            // Entries marked assume-unchanged would hide real edits from
            // `add -A`; clear the bit in the copy.
            let listing = base().args(["ls-files", "-v", "-z"]).output()?;
            let mut hidden = Vec::new();
            for rec in listing.split(|b| *b == 0).filter(|r| r.len() > 2) {
                if rec[0].is_ascii_lowercase() {
                    hidden.extend_from_slice(&rec[2..]);
                    hidden.push(0);
                }
            }
            if !hidden.is_empty() {
                base()
                    .args(["update-index", "--no-assume-unchanged", "-z", "--stdin"])
                    .stdin(hidden)
                    .output()?;
            }
        } else if let Some(head) = self.head_commit()? {
            base().args(["read-tree", &head]).output()?;
        }
        base().args(["add", "-A", "--", ":/"]).output()?;
        Ok(base().arg("write-tree").text()?)
    }

    /// Commits a tree as a parentless checkpoint commit.
    fn commit_tree(&self, tree: &str, message: &str) -> Result<String> {
        Ok(self
            .top_cmd()
            .env("GIT_AUTHOR_NAME", "agentcode")
            .env("GIT_AUTHOR_EMAIL", "agentcode@localhost")
            .env("GIT_COMMITTER_NAME", "agentcode")
            .env("GIT_COMMITTER_EMAIL", "agentcode@localhost")
            .args(["commit-tree", "--no-gpg-sign", "-m", message, tree])
            .text()?)
    }

    /// Runs `update-ref --stdin` with reflogs off.
    fn update_refs(&self, script: String) -> Result<()> {
        self.top_cmd()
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
        let cp = self.snapshot_to_ref(&git_ref, &message)?;
        if side == Side::Before {
            let start = repo::start_ref(session)?;
            if self.ref_commit(&start)?.is_none() {
                self.update_refs(format!("create {start} {}\n", cp.id))?;
            }
        }
        Ok(cp)
    }

    fn ref_commit(&self, git_ref: &str) -> Result<Option<String>> {
        Ok(self
            .top_cmd()
            .args([
                "rev-parse",
                "--verify",
                "-q",
                &format!("{git_ref}^{{commit}}"),
            ])
            .probe()?)
    }

    /// The commit id behind a stored point. `Now` has none.
    pub(crate) fn commit_of(&self, session: &SessionId, point: &Point) -> Result<String> {
        let git_ref = match point {
            Point::Start => repo::start_ref(session)?,
            Point::Before(t) => repo::turn_ref(session, t, Side::Before.as_str())?,
            Point::After(t) => repo::turn_ref(session, t, Side::After.as_str())?,
            Point::Checkpoint(id) => {
                let hex = !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit());
                if !hex {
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
        self.ref_commit(&git_ref)?
            .ok_or_else(|| WorkspaceError::CheckpointNotFound {
                point: point.label(),
            })
    }

    /// The tree id at a point. `Now` snapshots the working tree without
    /// storing a ref.
    pub(crate) fn tree_of(&self, session: &SessionId, point: &Point) -> Result<String> {
        if *point == Point::Now {
            return self.snapshot_tree();
        }
        let commit = self.commit_of(session, point)?;
        Ok(self
            .top_cmd()
            .args(["rev-parse", "--verify", &format!("{commit}^{{tree}}")])
            .text()?)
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

/// True when `git_ref` is one of this crate's hidden refs.
pub fn is_checkpoint_ref(git_ref: &str) -> bool {
    git_ref.starts_with(CHECKPOINT_REF_ROOT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::{Discovery, discover};

    fn isolated(dir: &Path) -> GitConfig {
        let cfg = dir.join("gitconfig");
        std::fs::write(&cfg, "").unwrap();
        GitConfig {
            program: "git".into(),
            env: vec![
                ("GIT_CONFIG_GLOBAL".into(), cfg.into_os_string()),
                ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
                ("GIT_AUTHOR_NAME".into(), "T".into()),
                ("GIT_AUTHOR_EMAIL".into(), "t@example.invalid".into()),
                ("GIT_COMMITTER_NAME".into(), "T".into()),
                ("GIT_COMMITTER_EMAIL".into(), "t@example.invalid".into()),
            ],
        }
    }

    /// The fast path (a copy of the user's index) works on its own, and
    /// clears assume-unchanged so edits behind it are captured.
    #[test]
    fn snapshot_from_a_copied_index() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("r");
        std::fs::create_dir(&root).unwrap();
        let git = isolated(tmp.path());
        let run = |args: &[&str]| Git::new(&git, &root).args(args).output().unwrap();
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a"), "a\n").unwrap();
        run(&["add", "a"]);
        run(&["commit", "-q", "-m", "i"]);
        run(&["update-index", "--assume-unchanged", "a"]);
        std::fs::write(root.join("a"), "b\n").unwrap();
        std::fs::write(root.join("u"), "u\n").unwrap();
        let Discovery::Repo(info) = discover(&git, &root) else {
            panic!("not a repository");
        };
        let repo = Repo {
            git: &git,
            info: &info,
            root: &root,
        };
        let index = tmp.path().join("index-copy");
        std::fs::copy(info.git_dir.join("index"), &index).unwrap();
        let tree = repo.snapshot_into(&index, true).unwrap();
        let blob = |p: &str| {
            Git::new(&git, &root)
                .args(["cat-file", "blob", &format!("{tree}:{p}")])
                .text()
                .unwrap()
        };
        assert_eq!(blob("a"), "b");
        assert_eq!(blob("u"), "u");
    }
}
