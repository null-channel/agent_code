//! A project's remote, through the workspace service's git
//! (docs/machines-and-git.md sections 4 and 5): `Project.remote`, the
//! fetch before a session, and the git and `gh` setup that
//! `project/create`, `workspace/status`, `workspace/push` and
//! `workspace/pull_request` use.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ac_protocol::ErrorObject;
use ac_protocol::model::{Project, ProjectRemote};
use ac_workspace::{Forward, GitConfig, NetLimits, OriginCache, RemoteGit, find_program};

use crate::server::Shared;

/// The capability `workspace/status` and `workspace/push` name when the
/// server has no git.
pub const PUSH: &str = "workspace.push";
/// The capability named when `gh` was not found.
pub const GITHUB: &str = "projects.github";

/// The remotes of project roots, read when answering and never stored.
fn origins() -> &'static OriginCache {
    static CACHE: OnceLock<OriginCache> = OnceLock::new();
    CACHE.get_or_init(OriginCache::new)
}

/// The `origin` of the repository at `root`, credentials removed. Blocking
/// (it may run git when its cached answer may be stale); cheap while the
/// repository's configuration is unchanged.
pub(crate) fn project_remote(root: &str) -> Option<ProjectRemote> {
    origins().get(&GitConfig::default(), Path::new(root))
}

/// Forgets the cached remote of `root` (after a call made or changed it).
pub(crate) fn forget_remote(root: &str) {
    origins().forget(Path::new(root));
}

/// The `gh` program `[projects] gh` names, when it is there.
pub(crate) fn gh_program(shared: &Shared) -> Option<PathBuf> {
    find_program(Path::new(&shared.config.limits.projects.gh))
}

/// Git and `gh` as this server runs them for remotes; `None` when the
/// workspace service has no git.
pub(crate) fn remote_git(shared: &Shared) -> Option<RemoteGit> {
    let git = shared.services.workspace.git()?;
    let l = &shared.config.limits;
    Some(RemoteGit {
        git,
        gh: gh_program(shared),
        limits: NetLimits {
            clone: l.git_clone_timeout,
            fetch: l.git_fetch_timeout,
            push: l.git_push_timeout,
        },
    })
}

/// Runs blocking work on Tokio's blocking pool.
pub(crate) async fn blocking<T, F>(f: F) -> Result<T, ErrorObject>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ErrorObject::internal(format!("a git task failed: {e}")))
}

/// Before a session starts in `project` (choice 6): `git fetch origin`,
/// then a fast-forward of a clean checkout that is only behind. Off with
/// `[projects] fetch = false`; nothing in a project without an `origin`.
/// Never fails: what went wrong is logged.
pub(crate) async fn fetch_before_session(shared: &Shared, project: &Project) {
    if !shared.config.limits.projects.fetch || project.machine_id.is_some() {
        return;
    }
    let Some(rg) = remote_git(shared) else {
        return;
    };
    let root = project.root.clone();
    let outcome = blocking(move || {
        project_remote(&root)?;
        Some(rg.fetch_and_forward(Path::new(&root)))
    })
    .await;
    match outcome {
        Ok(None) => {}
        Ok(Some(Ok(Forward::Forwarded))) => {
            tracing::info!(project = %project.id, "fast-forwarded the project before a session");
        }
        Ok(Some(Ok(f))) => {
            tracing::debug!(project = %project.id, outcome = ?f, "fetched before a session");
        }
        Ok(Some(Err(e))) => {
            // The error has had credentials removed.
            tracing::warn!(project = %project.id, error = %e.sentence(), "the fetch before a session failed");
        }
        Err(e) => tracing::warn!(error = %e.message, "the fetch before a session failed"),
    }
}
