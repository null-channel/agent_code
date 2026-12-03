//! `session/*` (except sync), `turn/*` and `request/respond`: each routed to
//! the session's actor.

use ac_protocol::ErrorObject;
use ac_protocol::methods::{
    RequestRespondParams, SessionCreateParams, SessionCreateResult, SessionDeleteParams,
    SessionDeleteResult, SessionForkParams, SessionGetParams, SessionGetResult, SessionListParams,
    SessionSetConfigParams, SessionUpdateParams, TurnInterruptParams, TurnStartParams,
    TurnSteerParams,
};
use ac_protocol::model::{ClientKind, ResolvedBy};

use super::{Ctx, Reply, ok};
use crate::actor::Command;
use crate::hub;

pub(super) async fn list(ctx: &mut Ctx<'_>, p: SessionListParams) -> Result<Reply, ErrorObject> {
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
    ok(SessionCreateResult { session })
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
    let id = p.session_id.clone();
    let session = ctx
        .shared
        .db
        .rpc(move |s| async move { s.session(id).await })
        .await?
        .ok_or_else(|| ErrorObject::not_found(p.session_id.as_str()))?;
    ok(SessionGetResult { session })
}

pub(super) async fn update(
    ctx: &mut Ctx<'_>,
    p: SessionUpdateParams,
) -> Result<Reply, ErrorObject> {
    let r = hub::call(ctx.shared, &p.session_id, |reply| Command::Update {
        title: p.title,
        archived: p.archived,
        reply,
    })
    .await?;
    ok(r)
}

pub(super) async fn delete(
    ctx: &mut Ctx<'_>,
    p: SessionDeleteParams,
) -> Result<Reply, ErrorObject> {
    hub::call(ctx.shared, &p.session_id, |reply| Command::Delete { reply }).await?;
    ctx.conn.sessions.remove(&p.session_id);
    ok(SessionDeleteResult {})
}

pub(super) async fn fork(ctx: &mut Ctx<'_>, p: SessionForkParams) -> Result<Reply, ErrorObject> {
    let sid = p.session_id.clone();
    let r = hub::call(ctx.shared, &sid, |reply| Command::Fork { params: p, reply }).await?;
    ok(r)
}

pub(super) async fn set_config(
    ctx: &mut Ctx<'_>,
    p: SessionSetConfigParams,
) -> Result<Reply, ErrorObject> {
    let r = hub::call(ctx.shared, &p.session_id, |reply| Command::SetConfig {
        key: p.key,
        value: p.value,
        reply,
    })
    .await?;
    ok(r)
}

pub(super) async fn turn_start(
    ctx: &mut Ctx<'_>,
    p: TurnStartParams,
) -> Result<Reply, ErrorObject> {
    let r = hub::call(ctx.shared, &p.session_id, |reply| Command::StartTurn {
        input: p.input,
        reply,
    })
    .await?;
    ok(r)
}

pub(super) async fn turn_steer(
    ctx: &mut Ctx<'_>,
    p: TurnSteerParams,
) -> Result<Reply, ErrorObject> {
    let r = hub::call(ctx.shared, &p.session_id, |reply| Command::Steer {
        input: p.input,
        reply,
    })
    .await?;
    ok(r)
}

pub(super) async fn turn_interrupt(
    ctx: &mut Ctx<'_>,
    p: TurnInterruptParams,
) -> Result<Reply, ErrorObject> {
    let r = hub::call(ctx.shared, &p.session_id, |reply| Command::Interrupt {
        reply,
    })
    .await?;
    ok(r)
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
    let r = hub::call(ctx.shared, &p.session_id, |reply| Command::Respond {
        request_id: p.request_id,
        resolution: p.resolution,
        by,
        reply,
    })
    .await?;
    ok(r)
}
