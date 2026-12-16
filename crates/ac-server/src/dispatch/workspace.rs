//! `workspace/diff`, `workspace/revert` and `fs/*`, through the workspace
//! service.

use ac_protocol::methods::{
    DiffPoint, FsListParams, FsReadParams, FsRoot, FsSearchParams, WorkspaceDiffParams,
    WorkspaceDiffResult, WorkspaceRevertParams,
};
use ac_protocol::model::{Session, Turn};
use ac_protocol::{ErrorObject, SessionId};

use super::{Ctx, Reply, ok, via_actor};
use crate::actor::Command;
use crate::services::WorkspaceCtx;
use crate::services::workspace::CHECKPOINTS;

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

async fn session_ctx(ctx: &Ctx<'_>, session: &Session) -> Result<WorkspaceCtx, ErrorObject> {
    let pid = session.project_id.clone();
    let project = ctx
        .shared
        .db
        .rpc(move |s| async move { s.project(pid).await })
        .await?
        .ok_or_else(|| ErrorObject::internal("the session's project is missing"))?;
    Ok(WorkspaceCtx {
        path: session.workspace.path().unwrap_or(&project.root).to_owned(),
        project,
        session_id: Some(session.id.clone()),
    })
}

async fn turns(ctx: &Ctx<'_>, sid: &SessionId) -> Result<Vec<Turn>, ErrorObject> {
    let id = sid.clone();
    ctx.shared
        .db
        .rpc(move |s| async move { s.session_turns(id).await })
        .await
}

fn find<'t>(turns: &'t [Turn], point: &DiffPoint) -> Result<Option<&'t Turn>, ErrorObject> {
    match point {
        DiffPoint::Turn(id) => turns
            .iter()
            .find(|t| t.id == *id)
            .map(Some)
            .ok_or_else(|| ErrorObject::not_found(id.as_str())),
        _ => Ok(None),
    }
}

/// The checkpoint a point names: as `from`, before the turn; as `to` or
/// `at`, after it. `Ok(None)` is the working tree.
fn checkpoint(
    turns: &[Turn],
    point: &DiffPoint,
    older: bool,
) -> Result<Option<String>, ErrorObject> {
    let missing = || ErrorObject::unsupported(CHECKPOINTS);
    match point {
        DiffPoint::Now => Ok(None),
        DiffPoint::Start => turns
            .first()
            .and_then(|t| t.checkpoint.as_ref())
            .and_then(|c| c.before.clone())
            .map(Some)
            .ok_or_else(missing),
        DiffPoint::Turn(_) => {
            let t = find(turns, point)?.ok_or_else(missing)?;
            let c = t.checkpoint.as_ref().ok_or_else(missing)?;
            let side = if older { &c.before } else { &c.after };
            match side {
                Some(s) => Ok(Some(s.clone())),
                None if !older && t.completed_at.is_none() => {
                    Err(ErrorObject::invalid_state("that turn is still running"))
                }
                None => Err(missing()),
            }
        }
    }
}

pub(super) async fn diff(ctx: &mut Ctx<'_>, p: WorkspaceDiffParams) -> Result<Reply, ErrorObject> {
    let session = load_session(ctx, &p.session_id).await?;
    let turns = turns(ctx, &p.session_id).await?;
    let caps = ctx.shared.services.workspace.capabilities();
    if !caps.checkpoints {
        return Err(ErrorObject::unsupported(CHECKPOINTS));
    }
    if turns.is_empty() {
        // Nothing has run, so nothing changed.
        return ok(WorkspaceDiffResult { files: Vec::new() });
    }
    let from = p.from.unwrap_or(DiffPoint::Start);
    let to = p.to.unwrap_or(DiffPoint::Now);
    let Some(from) = checkpoint(&turns, &from, true)? else {
        return Err(ErrorObject::invalid_param(
            "from",
            "`now` cannot be the older side of a diff",
        ));
    };
    let to = checkpoint(&turns, &to, false)?;
    let wctx = session_ctx(ctx, &session).await?;
    let mut files = ctx
        .shared
        .services
        .workspace
        .diff(&wctx, &from, to.as_deref(), p.paths.as_deref())
        .await
        .map_err(|e| e.to_error_object())?;
    crate::fit::fit_diffs(&mut files, ctx.shared.config.limits.result_bytes);
    let result = WorkspaceDiffResult { files };
    // Every changed file keeps its entry; when the entries alone are too
    // many for one message, the caller narrows the diff.
    if !crate::fit::fits_in_response(&result) {
        return Err(ErrorObject::invalid_param(
            "paths",
            format!(
                "the diff lists too many files ({}) to send in one message; \
                 narrow it with `paths`",
                result.files.len()
            ),
        ));
    }
    ok(result)
}

pub(super) async fn revert(
    ctx: &mut Ctx<'_>,
    p: WorkspaceRevertParams,
) -> Result<Reply, ErrorObject> {
    let sid = p.session_id.clone();
    via_actor(ctx, &sid, |reply| Command::Revert { params: p, reply }).await
}

/// The directory an `fs/*` call is scoped to.
async fn fs_ctx(ctx: &Ctx<'_>, root: &FsRoot) -> Result<(WorkspaceCtx, Vec<Turn>), ErrorObject> {
    match (&root.session_id, &root.project_id) {
        (Some(sid), None) => {
            let session = load_session(ctx, sid).await?;
            let w = session_ctx(ctx, &session).await?;
            Ok((w, turns(ctx, sid).await?))
        }
        (None, Some(pid)) => {
            crate::questions::require_workspace(pid)?;
            let id = pid.clone();
            let project = ctx
                .shared
                .db
                .rpc(move |s| async move { s.project(id).await })
                .await?
                .ok_or_else(|| ErrorObject::not_found(pid.as_str()))?;
            Ok((
                WorkspaceCtx {
                    path: project.root.clone(),
                    project,
                    session_id: None,
                },
                Vec::new(),
            ))
        }
        _ => Err(ErrorObject::invalid_params(
            "exactly one of `session_id` and `project_id` must be set",
        )),
    }
}

pub(super) async fn fs_list(ctx: &mut Ctx<'_>, p: FsListParams) -> Result<Reply, ErrorObject> {
    let (w, _) = fs_ctx(ctx, &p.root).await?;
    let r = ctx
        .shared
        .services
        .workspace
        .list(&w, &p.path)
        .await
        .map_err(|e| e.to_error_object())?;
    // `fs/list` has no way to say it was cut short.
    if !crate::fit::fits_in_response(&r) {
        return Err(ErrorObject::invalid_param(
            "path",
            format!(
                "the directory has too many entries ({}) to list in one message; \
                 list a subdirectory or use `fs/search`",
                r.entries.len()
            ),
        ));
    }
    ok(r)
}

pub(super) async fn fs_read(ctx: &mut Ctx<'_>, p: FsReadParams) -> Result<Reply, ErrorObject> {
    let (w, turns) = fs_ctx(ctx, &p.root).await?;
    let at = match &p.at {
        None | Some(DiffPoint::Now) => None,
        Some(point) => {
            if w.session_id.is_none() {
                return Err(ErrorObject::unsupported(CHECKPOINTS));
            }
            checkpoint(&turns, point, false)?
        }
    };
    let mut r = ctx
        .shared
        .services
        .workspace
        .read(&w, &p.path, p.range, at.as_deref())
        .await
        .map_err(|e| e.to_error_object())?;
    crate::fit::fit_read(&mut r, ctx.shared.config.limits.result_bytes);
    ok(r)
}

pub(super) async fn fs_search(ctx: &mut Ctx<'_>, p: FsSearchParams) -> Result<Reply, ErrorObject> {
    let (w, _) = fs_ctx(ctx, &p.root).await?;
    let mut r = ctx
        .shared
        .services
        .workspace
        .search(&w, &p.query, &p.kind, p.limit)
        .await
        .map_err(|e| e.to_error_object())?;
    crate::fit::fit_search(&mut r);
    ok(r)
}
