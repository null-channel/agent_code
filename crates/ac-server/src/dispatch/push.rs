//! `workspace/status`, `workspace/push` and `workspace/pull_request`: a
//! session's work against its project's remote
//! (docs/machines-and-git.md section 5).
//!
//! The status is read here, from the session's working directory; a push
//! and a pull request run on the session's actor (see
//! [`crate::actor::push`]), so they never overlap a turn.

use std::path::Path;

use ac_protocol::methods::{
    WorkspacePullRequestParams, WorkspacePushParams, WorkspaceStatusParams, WorkspaceStatusResult,
};
use ac_protocol::model::{Session, Workspace};
use ac_protocol::{ErrorObject, SessionId};
use ac_workspace::remote_url::github_repo;

use super::{Ctx, Reply, ok, via_actor};
use crate::actor::Command;
use crate::services::remote::{PUSH, blocking, remote_git};

async fn load_session(ctx: &Ctx<'_>, sid: &SessionId) -> Result<Session, ErrorObject> {
    let id = sid.clone();
    let session = ctx
        .shared
        .db
        .rpc(move |s| async move { s.session(id).await })
        .await?
        .ok_or_else(|| ErrorObject::not_found(sid.as_str()))?;
    crate::questions::require_workspace(&session.project_id)?;
    Ok(session)
}

/// The session's working directory: its worktree, or its project's root.
async fn working_dir(ctx: &Ctx<'_>, session: &Session) -> Result<String, ErrorObject> {
    if let Some(p) = session.workspace.path() {
        return Ok(p.to_owned());
    }
    let pid = session.project_id.clone();
    let project = ctx
        .shared
        .db
        .rpc(move |s| async move { s.project(pid).await })
        .await?
        .ok_or_else(|| ErrorObject::internal("the session's project is missing"))?;
    Ok(project.root)
}

pub(super) async fn status(
    ctx: &mut Ctx<'_>,
    p: WorkspaceStatusParams,
) -> Result<Reply, ErrorObject> {
    let session = load_session(ctx, &p.session_id).await?;
    let rg = remote_git(ctx.shared).ok_or_else(|| ErrorObject::unsupported(PUSH))?;
    let path = working_dir(ctx, &session).await?;
    if !Path::new(&path).is_dir() {
        return ok(WorkspaceStatusResult::default());
    }
    let worktree = matches!(session.workspace, Workspace::Worktree(_));
    let detail = p.detail;
    let (st, default, outgoing) = blocking(move || {
        let dir = Path::new(&path);
        let st = rg.status(dir);
        let default = st
            .as_ref()
            .ok()
            .filter(|s| s.remote.as_ref().and_then(github_repo).is_some() && rg.gh.is_some())
            .map(|_| rg.default_branch(dir, false));
        // The branch can stay unpublished even after a worktree push.
        // Supply the count against main separately from branch status.
        let outgoing = match (&st, detail) {
            (Ok(s), _) if worktree && s.remote.is_some() => {
                Some(rg.outgoing_to_main(dir, s, detail))
            }
            (Ok(s), true) => Some(rg.outgoing(dir, s)),
            _ => None,
        };
        (st, default, outgoing)
    })
    .await?;
    let st = st.map_err(|e| e.to_error_object())?;
    let outgoing = outgoing.transpose().map_err(|e| e.to_error_object())?;
    // Local only: when the remote's default branch is not known here,
    // `main` and `master` are taken as the default.
    let pull_requests = match (&default, &st.branch) {
        (Some(Some(d)), Some(b)) => d != b,
        (Some(None), Some(b)) => !matches!(b.as_str(), "main" | "master"),
        _ => false,
    };
    ok(WorkspaceStatusResult {
        git: st.git,
        branch: st.branch,
        remote: st.remote,
        changed: st.changed,
        published: st.published,
        ahead: st.ahead,
        behind: st.behind,
        pull_requests,
        unpushed: outgoing.as_ref().map(|o| o.unpushed),
        files: outgoing
            .as_ref()
            .map(|o| o.files.clone())
            .unwrap_or_default(),
        commits: outgoing.map(|o| o.commits).unwrap_or_default(),
    })
}

pub(super) async fn push(ctx: &mut Ctx<'_>, p: WorkspacePushParams) -> Result<Reply, ErrorObject> {
    let sid = p.session_id.clone();
    via_actor(ctx, &sid, |reply| Command::Push {
        message: p.message,
        reply,
    })
    .await
}

pub(super) async fn pull_request(
    ctx: &mut Ctx<'_>,
    p: WorkspacePullRequestParams,
) -> Result<Reply, ErrorObject> {
    let sid = p.session_id.clone();
    via_actor(ctx, &sid, |reply| Command::PullRequest { params: p, reply }).await
}
