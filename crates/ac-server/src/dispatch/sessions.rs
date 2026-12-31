//! `session/*` (except sync), `turn/*` and `request/respond`: each routed to
//! the session's actor.

use ac_protocol::methods::{
    RequestRespondParams, SessionCreateParams, SessionCreateResult, SessionDeleteParams,
    SessionForkParams, SessionGetParams, SessionGetResult, SessionListParams,
    SessionSetConfigParams, SessionUpdateParams, TurnInterruptParams, TurnStartParams,
    TurnSteerParams,
};
use ac_protocol::model::{ClientKind, ResolvedBy};
use ac_protocol::{ErrorObject, ProjectId, RpcResponse};

use super::{Ctx, Reply, ok, via_actor};
use crate::actor::Command;
use crate::hub;

pub(super) async fn list(ctx: &mut Ctx<'_>, p: SessionListParams) -> Result<Reply, ErrorObject> {
    // With machines, their sessions follow this server's.
    if let Some(page) = crate::relay::sessions::list(ctx.shared, &p).await {
        return ok(page?);
    }
    ok(ctx
        .shared
        .db
        .rpc(move |s| async move { s.list_sessions(p).await })
        .await?)
}

pub(super) async fn create(
    ctx: &mut Ctx<'_>,
    p: SessionCreateParams,
) -> Result<Reply, ErrorObject> {
    let session = crate::actor::create::create_session(ctx.shared, p).await?;
    // A session in an archived project brings the project back. The
    // session exists either way, so a failure here is only logged.
    if let Err(e) = unarchive(ctx, &session.project_id).await {
        tracing::warn!(error = %e.message, "unarchiving the new session's project failed");
    }
    // The response goes out before the `session.created` it caused.
    let result = serde_json::to_value(SessionCreateResult {
        session: session.clone(),
    })
    .map_err(|e| ErrorObject::internal(format!("cannot encode result: {e}")))?;
    ctx.out
        .push_response(RpcResponse::success(ctx.id.clone(), result.clone()));
    ctx.shared
        .feed
        .publish(crate::actor::create::session_created(&session));
    Ok(Reply::Pushed(Ok(result)))
}

async fn unarchive(ctx: &Ctx<'_>, id: &ProjectId) -> Result<(), ErrorObject> {
    let pid = id.clone();
    let project = ctx
        .shared
        .db
        .rpc(move |s| async move { s.project(pid).await })
        .await?;
    if let Some(project) = project {
        crate::server::arrange::unarchive_on_use(ctx.shared, project).await?;
    }
    Ok(())
}

pub(super) async fn get(ctx: &mut Ctx<'_>, p: SessionGetParams) -> Result<Reply, ErrorObject> {
    // A live actor has the freshest copy; otherwise the store's is current.
    if ctx.shared.hub.is_live(&p.session_id) {
        let session = hub::call(ctx.shared, &p.session_id, |reply| Command::GetSession {
            reply,
        })
        .await?;
        return ok(SessionGetResult { session });
    }
    ctx.shared.repair.wait(&p.session_id).await;
    let id = p.session_id.clone();
    let session = ctx
        .shared
        .db
        .rpc(move |s| async move { s.session(id).await })
        .await?
        .ok_or_else(|| ErrorObject::not_found(p.session_id.as_str()))?;
    ok(SessionGetResult { session })
}

// CONTRACT: local extension until session/move is part of ac-protocol.
pub(super) const MOVE: &str = "session/move";

pub(super) async fn move_session(
    ctx: &Ctx<'_>,
    raw: serde_json::Value,
) -> Result<Reply, ErrorObject> {
    use ac_protocol::model::Scope;
    if !ctx.conn.scopes.contains(&Scope::Operate) {
        return Err(ErrorObject::forbidden(Scope::Operate));
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        session_id: ac_protocol::SessionId,
        from_project_id: ProjectId,
        project_id: ProjectId,
    }
    let p: Params =
        serde_json::from_value(raw).map_err(|e| ErrorObject::invalid_params(e.to_string()))?;
    via_actor(ctx, &p.session_id, |reply| Command::Move {
        from: p.from_project_id,
        to: p.project_id,
        reply,
    })
    .await
}

pub(super) async fn update(
    ctx: &mut Ctx<'_>,
    p: SessionUpdateParams,
) -> Result<Reply, ErrorObject> {
    via_actor(ctx, &p.session_id, |reply| Command::Update {
        title: p.title,
        archived: p.archived,
        reply,
    })
    .await
}

pub(super) async fn delete(
    ctx: &mut Ctx<'_>,
    p: SessionDeleteParams,
) -> Result<Reply, ErrorObject> {
    let r = via_actor(ctx, &p.session_id, |reply| Command::Delete { reply }).await?;
    if matches!(r, Reply::Pushed(Ok(_))) {
        ctx.conn.sessions.remove(&p.session_id);
    }
    Ok(r)
}

pub(super) async fn fork(ctx: &mut Ctx<'_>, p: SessionForkParams) -> Result<Reply, ErrorObject> {
    let sid = p.session_id.clone();
    via_actor(ctx, &sid, |reply| Command::Fork { params: p, reply }).await
}

pub(super) async fn set_config(
    ctx: &mut Ctx<'_>,
    p: SessionSetConfigParams,
) -> Result<Reply, ErrorObject> {
    via_actor(ctx, &p.session_id, |reply| Command::SetConfig {
        key: p.key,
        value: p.value,
        reply,
    })
    .await
}

pub(super) async fn turn_start(
    ctx: &mut Ctx<'_>,
    p: TurnStartParams,
) -> Result<Reply, ErrorObject> {
    via_actor(ctx, &p.session_id, |reply| Command::StartTurn {
        input: p.input,
        reply,
    })
    .await
}

pub(super) async fn turn_steer(
    ctx: &mut Ctx<'_>,
    p: TurnSteerParams,
) -> Result<Reply, ErrorObject> {
    via_actor(ctx, &p.session_id, |reply| Command::Steer {
        input: p.input,
        reply,
    })
    .await
}

pub(super) async fn turn_interrupt(
    ctx: &mut Ctx<'_>,
    p: TurnInterruptParams,
) -> Result<Reply, ErrorObject> {
    via_actor(ctx, &p.session_id, |reply| Command::Interrupt { reply }).await
}

pub(super) async fn respond(
    ctx: &mut Ctx<'_>,
    p: RequestRespondParams,
) -> Result<Reply, ErrorObject> {
    let by = match &ctx.conn.client {
        Some(c) => ResolvedBy {
            client: c.name.clone(),
            kind: Some(c.kind.clone()),
        },
        None => ResolvedBy {
            client: "unknown".to_owned(),
            kind: Some(ClientKind::Other),
        },
    };
    via_actor(ctx, &p.session_id, |reply| Command::Respond {
        request_id: p.request_id,
        resolution: p.resolution,
        by,
        reply,
    })
    .await
}
