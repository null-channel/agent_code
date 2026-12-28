//! [`Workspace`]: the one type the server calls.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ac_protocol::methods::{
    FsListResult, FsReadParams, FsReadResult, FsSearchKind, FsSearchResult, WorkspaceDiffParams,
    WorkspaceDiffResult,
};
use ac_protocol::model::{Changes, LineRange, WorktreeWorkspace};
use ac_protocol::{SessionId, TurnId};

use crate::checkpoint::{Checkpoint, Point, Repo, Side};
use crate::error::{Result, WorkspaceError};
use crate::fs::{self, FsLimits};
use crate::git::GitConfig;
use crate::repo::{self, Discovery, RepoInfo};
use crate::revert::{self, RevertOutcome};
use crate::worktree::{self, WorktreeInfo, WorktreeRemoval, WorktreeRequest};
use crate::{diff, fs::read};

/// Settings for a [`Workspace`].
#[derive(Debug, Clone, Default)]
pub struct WorkspaceOptions {
    /// How to run git.
    pub git: GitConfig,
    /// Limits for `fs/*`.
    pub fs: FsLimits,
}

struct Inner {
    root: PathBuf,
    options: WorkspaceOptions,
    repo: std::result::Result<RepoInfo, String>,
}

/// One workspace root: a project root or a session's worktree.
///
/// Cheap to clone. Every method is async and runs its blocking work (git
/// child processes, file walks) on tokio's blocking pool, so it must be
/// called inside a tokio runtime. Methods that need git return
/// [`WorkspaceError::CheckpointsUnavailable`] when the root is not in a git
/// repository; `fs_*` methods always work.
///
/// The caller serialises calls per session (the session actor does); calls
/// for different sessions may run concurrently.
#[derive(Clone)]
pub struct Workspace {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workspace")
            .field("root", &self.inner.root)
            .field("repo", &self.inner.repo)
            .finish()
    }
}

async fn blocking<T, F>(f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| WorkspaceError::Task(e.to_string()))?
}

impl Workspace {
    /// Opens `root`, which must be an existing directory, and finds its git
    /// repository if it has one.
    pub async fn open(root: impl Into<PathBuf>, options: WorkspaceOptions) -> Result<Self> {
        let root = root.into();
        blocking(move || Self::open_blocking(&root, options)).await
    }

    /// [`Workspace::open`] without a runtime.
    pub fn open_blocking(root: &Path, options: WorkspaceOptions) -> Result<Self> {
        let root = root
            .canonicalize()
            .map_err(|e| WorkspaceError::io(format!("opening `{}`", root.display()), e))?;
        if !root.is_dir() {
            return Err(WorkspaceError::io(
                format!("opening `{}`", root.display()),
                std::io::Error::new(std::io::ErrorKind::NotADirectory, "not a directory"),
            ));
        }
        let repo = match repo::discover(&options.git, &root) {
            Discovery::Repo(info) => Ok(info),
            Discovery::Unavailable(reason) => Err(reason),
        };
        Ok(Self {
            inner: Arc::new(Inner {
                root,
                options,
                repo,
            }),
        })
    }

    /// The canonical root every relative path is resolved against.
    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    /// The repository, or `None` when checkpoints are unavailable.
    pub fn repo_info(&self) -> Option<&RepoInfo> {
        self.inner.repo.as_ref().ok()
    }

    /// True when checkpoints, diffs, revert and worktrees work here
    /// (`workspace.checkpoints`).
    pub fn has_checkpoints(&self) -> bool {
        self.inner.repo.is_ok()
    }

    /// Runs `f` with git access on the blocking pool.
    async fn with_repo<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Repo<'_>) -> Result<T> + Send + 'static,
    {
        let inner = Arc::clone(&self.inner);
        blocking(move || {
            let info =
                inner
                    .repo
                    .as_ref()
                    .map_err(|reason| WorkspaceError::CheckpointsUnavailable {
                        reason: reason.clone(),
                    })?;
            let repo = Repo {
                git: &inner.options.git,
                info,
                root: &inner.root,
            };
            f(&repo)
        })
        .await
    }

    // ---- checkpoints -------------------------------------------------

    /// Takes the checkpoint before or after a turn and stores it under a
    /// hidden ref. The first `before` checkpoint of a session is also its
    /// `start`. Taking the same one again replaces it.
    pub async fn checkpoint(
        &self,
        session: &SessionId,
        turn: &TurnId,
        side: Side,
    ) -> Result<Checkpoint> {
        let (s, t) = (session.clone(), turn.clone());
        self.with_repo(move |r| r.checkpoint(&s, &t, side)).await
    }

    /// The checkpoint id at a point, without taking one. `Now` is an error.
    pub async fn checkpoint_id(&self, session: &SessionId, point: Point) -> Result<String> {
        let s = session.clone();
        self.with_repo(move |r| r.commit_of(&s, &point)).await
    }

    /// Deletes every hidden ref of a session (on `session/delete`). Returns
    /// how many there were.
    pub async fn delete_checkpoints(&self, session: &SessionId) -> Result<usize> {
        let s = session.clone();
        self.with_repo(move |r| r.delete_session(&s)).await
    }

    /// Makes the checkpoints `ids` (commit ids, as in `Turn.checkpoint`) of
    /// session `from` belong to session `to` as well, for a fork whose copied
    /// turns name them: `to` gets its own hidden ref for each, so they live
    /// as long as either session, and [`Workspace::delete_checkpoints`] of
    /// one never removes a commit the other still holds. `to` reaches them
    /// by id ([`Point::Checkpoint`]). When `from`'s `start` is among them
    /// and `to` has none yet, it also becomes `to`'s `start`. An id that is
    /// not a checkpoint `from` holds is
    /// [`WorkspaceError::CheckpointNotFound`], and then nothing is shared.
    /// Sharing again is harmless. Returns the new refs.
    pub async fn share_checkpoints(
        &self,
        from: &SessionId,
        to: &SessionId,
        ids: Vec<String>,
    ) -> Result<Vec<Checkpoint>> {
        let (from, to) = (from.clone(), to.clone());
        self.with_repo(move |r| r.share_checkpoints(&from, &to, &ids))
            .await
    }

    // ---- diffs -------------------------------------------------------

    /// Compare checkpoint branches. The original worktree branch is a
    /// fallback for sessions created before checkpoints recorded it.
    pub async fn branch_switch(
        &self,
        from: String,
        to: Option<String>,
        initial: Option<String>,
    ) -> Result<Option<crate::BranchSwitch>> {
        self.with_repo(move |r| r.branch_switch(&from, to.as_deref(), initial))
            .await
    }

    /// Per-file diffs from `from` to `to`, optionally only under `paths`
    /// (relative to the root; field `paths`). Rename detection only pairs
    /// paths that both pass the filter.
    pub async fn diff(
        &self,
        session: &SessionId,
        from: Point,
        to: Point,
        paths: Option<Vec<String>>,
    ) -> Result<WorkspaceDiffResult> {
        let s = session.clone();
        let root = self.inner.root.clone();
        self.with_repo(move |r| {
            let paths = paths
                .map(|p| fs::path::normalize_all(&root, "paths", &p))
                .transpose()?;
            let a = r.tree_of(&s, &from)?;
            let b = r.tree_of(&s, &to)?;
            let files = diff::file_diffs(r, &a, &b, paths.as_deref())?;
            Ok(WorkspaceDiffResult { files })
        })
        .await
    }

    /// `workspace/diff`, applying the protocol's meaning of each point.
    pub async fn diff_params(&self, params: &WorkspaceDiffParams) -> Result<WorkspaceDiffResult> {
        self.diff(
            &params.session_id,
            Point::diff_from(params.from.as_ref()),
            Point::diff_to(params.to.as_ref()),
            params.paths.clone(),
        )
        .await
    }

    /// Files changed, lines added and lines removed from `from` to `to`.
    pub async fn changes(&self, session: &SessionId, from: Point, to: Point) -> Result<Changes> {
        let s = session.clone();
        self.with_repo(move |r| {
            let a = r.tree_of(&s, &from)?;
            let b = r.tree_of(&s, &to)?;
            diff::changes(r, &a, &b)
        })
        .await
    }

    /// The Changes number of a finished turn (metrics.md 1.1): between the
    /// checkpoints before and after it.
    pub async fn turn_changes(&self, session: &SessionId, turn: &TurnId) -> Result<Changes> {
        self.changes(
            session,
            Point::Before(turn.clone()),
            Point::After(turn.clone()),
        )
        .await
    }

    // ---- revert ------------------------------------------------------

    /// Restores the working tree (or only `paths`; field `paths`) to `to`.
    /// Files created since are removed and deleted files come back. Refuses
    /// with [`WorkspaceError::RevertBlocked`] when that would lose work no
    /// checkpoint holds; otherwise first stores a safety snapshot. A failure
    /// after the working tree started changing is
    /// [`WorkspaceError::RevertIncomplete`], which names the safety snapshot
    /// for [`Workspace::restore_safety`].
    pub async fn revert(
        &self,
        session: &SessionId,
        to: Point,
        paths: Option<Vec<String>>,
    ) -> Result<RevertOutcome> {
        let s = session.clone();
        let root = self.inner.root.clone();
        self.with_repo(move |r| {
            let paths = paths
                .map(|p| fs::path::normalize_all(&root, "paths", &p))
                .transpose()?;
            revert::revert(r, &s, &to, paths.as_deref())
        })
        .await
    }

    /// Puts the working tree back to the safety snapshot a revert took, named
    /// by its ref (`RevertOutcome::safety`'s `git_ref`, or the one in
    /// [`WorkspaceError::RevertIncomplete`]). Use it to recover from a revert
    /// that failed part way, or to undo one. Only safety snapshots of
    /// `session` are accepted (field `safety`). It is itself a revert and
    /// takes its own safety snapshot.
    pub async fn restore_safety(
        &self,
        session: &SessionId,
        safety_ref: &str,
    ) -> Result<RevertOutcome> {
        let s = session.clone();
        let safety_ref = safety_ref.to_owned();
        self.with_repo(move |r| revert::restore_safety(r, &s, &safety_ref))
            .await
    }

    /// True when the working tree (tracked plus untracked files that are not
    /// ignored, as a checkpoint records it) is exactly the state at `point`.
    ///
    /// This is what the server calls after a driver with the
    /// `ConversationAndFiles` rewind capability rewound the files itself
    /// (docs/agents.md section 10): it verifies the driver's work against
    /// the server's own checkpoint before trusting it. `Point::Now` is
    /// always true.
    pub async fn matches_checkpoint(&self, session: &SessionId, point: Point) -> Result<bool> {
        let s = session.clone();
        self.with_repo(move |r| {
            if point == Point::Now {
                return Ok(true);
            }
            let expected = r.tree_of(&s, &point)?;
            Ok(r.snapshot_tree()? == expected)
        })
        .await
    }

    /// `workspace/revert`'s file half: restore the state before `to_turn`.
    pub async fn revert_to_turn(
        &self,
        session: &SessionId,
        to_turn: &TurnId,
        paths: Option<Vec<String>>,
    ) -> Result<RevertOutcome> {
        self.revert(session, Point::Before(to_turn.clone()), paths)
            .await
    }

    // ---- worktrees ---------------------------------------------------

    /// Creates a worktree at `<data_dir>/<name>` on a new branch, and records
    /// that this service created the branch.
    pub async fn create_worktree(
        &self,
        data_dir: impl Into<PathBuf>,
        request: WorktreeRequest,
    ) -> Result<WorktreeWorkspace> {
        let dir = data_dir.into();
        self.with_repo(move |r| worktree::create(r, &dir, &request, None))
            .await
    }

    /// Like [`Workspace::create_worktree`], but the worktree's files start
    /// as the state at `at` (a checkpoint of `session`, or any checkpoint by
    /// id; `Point::Now` is the working tree as it is) instead of the base
    /// commit's. For a fork of a worktree session: the new worktree starts
    /// from the files of the turn it forks at. The new branch still points
    /// at the base commit and its index matches it, so the files that differ
    /// show as uncommitted changes and untracked files. When the files cannot
    /// be written the worktree and branch are removed again.
    pub async fn create_worktree_at(
        &self,
        data_dir: impl Into<PathBuf>,
        request: WorktreeRequest,
        session: &SessionId,
        at: Point,
    ) -> Result<WorktreeWorkspace> {
        let dir = data_dir.into();
        let s = session.clone();
        self.with_repo(move |r| {
            let tree = r.tree_of(&s, &at)?;
            worktree::create(r, &dir, &request, Some(&tree))
        })
        .await
    }

    /// Every worktree of the repository, the main one first.
    pub async fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>> {
        self.with_repo(worktree::list).await
    }

    /// Removes a linked worktree that lies under `data_dir` (the directory
    /// given to [`Workspace::create_worktree`]); any other path is refused
    /// with [`WorkspaceError::WorktreeOutsideDataDir`]. Its branch is deleted
    /// only when this service created it and it has no commits of its own.
    /// Without `force` a worktree with changes is refused
    /// ([`WorkspaceError::WorktreeDirty`]). When the worktree is gone but its
    /// branch could not be deleted, this succeeds and the problem is in
    /// [`WorktreeRemoval::branch_error`].
    pub async fn remove_worktree(
        &self,
        data_dir: impl Into<PathBuf>,
        path: impl Into<PathBuf>,
        force: bool,
    ) -> Result<WorktreeRemoval> {
        let (dir, path) = (data_dir.into(), path.into());
        self.with_repo(move |r| worktree::remove(r, &dir, &path, force))
            .await
    }

    // ---- files -------------------------------------------------------

    /// `fs/list`: a directory's entries (empty path for the root).
    pub async fn fs_list(&self, path: &str) -> Result<FsListResult> {
        let inner = Arc::clone(&self.inner);
        let path = path.to_owned();
        blocking(move || fs::list::list_dir(&inner.root, &path, &inner.options.fs)).await
    }

    /// `fs/read` of the working tree.
    pub async fn fs_read(&self, path: &str, range: Option<LineRange>) -> Result<FsReadResult> {
        let inner = Arc::clone(&self.inner);
        let path = path.to_owned();
        blocking(move || {
            read::read_file(
                &inner.root,
                &path,
                range.as_ref(),
                inner.options.fs.read_max_bytes,
            )
        })
        .await
    }

    /// `fs/read` of a file as it was at a checkpoint. `Point::Now` reads the
    /// working tree.
    pub async fn read_at(
        &self,
        session: &SessionId,
        at: Point,
        path: &str,
        range: Option<LineRange>,
    ) -> Result<FsReadResult> {
        if at == Point::Now {
            return self.fs_read(path, range).await;
        }
        let s = session.clone();
        let path = path.to_owned();
        let root = self.inner.root.clone();
        let cap = self.inner.options.fs.read_max_bytes;
        self.with_repo(move |r| {
            read::check_range(range.as_ref())?;
            let rel = fs::path::normalize(&root, "path", &path)?;
            let commit = r.commit_of(&s, &at)?;
            crate::blob::read_blob(r, &commit, &rel, &path, range.as_ref(), cap)
        })
        .await
    }

    /// `fs/read` with its `at` param. `session` is the session the root was
    /// chosen by (`None` for a project root); `at` other than `now` needs
    /// one.
    pub async fn fs_read_params(
        &self,
        session: Option<&SessionId>,
        params: &FsReadParams,
    ) -> Result<FsReadResult> {
        match (&params.at, session) {
            (None | Some(ac_protocol::methods::DiffPoint::Now), _) => {
                self.fs_read(&params.path, params.range).await
            }
            (Some(at), Some(s)) => {
                self.read_at(s, Point::read_at(Some(at)), &params.path, params.range)
                    .await
            }
            (Some(_), None) => Err(WorkspaceError::CheckpointsUnavailable {
                reason: "reading at a checkpoint needs a session root".to_owned(),
            }),
        }
    }

    /// `fs/search`. An unknown `kind` is `invalid_params` (field `kind`).
    pub async fn fs_search(
        &self,
        query: &str,
        kind: FsSearchKind,
        limit: Option<u32>,
    ) -> Result<FsSearchResult> {
        let inner = Arc::clone(&self.inner);
        let query = query.to_owned();
        blocking(move || {
            let l = &inner.options.fs;
            match kind {
                FsSearchKind::Files => Ok(fs::search::search_files(&inner.root, &query, limit, l)),
                FsSearchKind::Content => fs::search::search_content(&inner.root, &query, limit, l),
                FsSearchKind::Unknown(k) => Err(WorkspaceError::param(
                    "kind",
                    format!("unknown search kind `{k}`"),
                )),
            }
        })
        .await
    }
}
