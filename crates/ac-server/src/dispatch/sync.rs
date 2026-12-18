//! `session/subscribe`, `session/unsubscribe`, `session/items` and
//! `session/item` (protocol.md section 8).

use ac_protocol::framing::MAX_MESSAGE_BYTES;
use ac_protocol::methods::{
    SessionItemParams, SessionItemResult, SessionItemsParams, SessionSubscribeParams,
    SessionUnsubscribeParams, SessionUnsubscribeResult,
};
use ac_protocol::model::{Item, ItemBody, ToolKind};
use ac_protocol::{ErrorObject, SessionId};
use ac_store::{ImageData, PageCursor, Window};

use super::{Ctx, Reply, ok};
use crate::actor::{Command, Subscriber};
use crate::fit::{self, ENVELOPE_RESERVE, FitLimits};
use crate::hub;

pub(super) async fn subscribe(
    ctx: &mut Ctx<'_>,
    p: SessionSubscribeParams,
) -> Result<Reply, ErrorObject> {
    let sid = p.session_id.clone();
    hub::send(
        ctx.shared,
        &sid,
        Command::Subscribe {
            sub: Subscriber {
                conn: ctx.conn.id,
                outbound: ctx.out.clone(),
            },
            rpc_id: ctx.id.clone(),
            params: p,
        },
    )
    .await?;
    ctx.conn.sessions.insert(sid);
    Ok(Reply::Sent)
}

pub(super) fn unsubscribe(
    ctx: &mut Ctx<'_>,
    p: SessionUnsubscribeParams,
) -> Result<Reply, ErrorObject> {
    ctx.conn.sessions.remove(&p.session_id);
    let _ = ctx
        .shared
        .hub
        .send_live(&p.session_id, Command::Unsubscribe { conn: ctx.conn.id });
    ok(SessionUnsubscribeResult {})
}

pub(super) async fn items(ctx: &mut Ctx<'_>, p: SessionItemsParams) -> Result<Reply, ErrorObject> {
    let cursor = match (p.before_item, p.before_turn) {
        (Some(i), None) => PageCursor::BeforeItem(i),
        (None, Some(t)) => PageCursor::BeforeTurn(t),
        _ => {
            return Err(ErrorObject::invalid_params(
                "exactly one of `before_item` and `before_turn` must be set",
            ));
        }
    };
    let window = Window {
        turns: p
            .limit
            .unwrap_or(ac_store::history::DEFAULT_WINDOW_TURNS)
            .max(1),
        max_bytes: MAX_MESSAGE_BYTES as u64 - ENVELOPE_RESERVE,
        images: ImageData::Omit,
    };
    let sid = p.session_id;
    let page = ctx
        .shared
        .db
        .rpc(move |s| async move { s.items_page(sid, cursor, window).await })
        .await?;
    ok(page.into_result())
}

pub(super) async fn item(ctx: &mut Ctx<'_>, p: SessionItemParams) -> Result<Reply, ErrorObject> {
    let sid = p.session_id;
    let mut item = if ctx.shared.hub.is_live(&sid) {
        hub::call(ctx.shared, &sid, |reply| Command::GetItem {
            item_id: p.item_id,
            reply,
        })
        .await?
    } else {
        let id = sid.clone();
        ctx.shared
            .db
            .rpc(move |s| async move { s.session_item(id, p.item_id).await })
            .await?
    };
    if let Some(details) = delegation(ctx, sid, &item).await
        && let ItemBody::ToolCall(call) = &mut item.body
        && let Some(serde_json::Value::Object(input)) = &mut call.input
    {
        input.insert("subagentDetails".into(), details);
    }
    ok(SessionItemResult {
        item: fit::for_item_response(item, item_limits(ctx)),
    })
}

// Enrich only explicit full-item reads. A missing driver, withdrawn trust or
// unavailable local history must never prevent reading the original item.
async fn delegation(ctx: &Ctx<'_>, sid: SessionId, item: &Item) -> Option<serde_json::Value> {
    let readers = &ctx.shared.services.subagent_history;
    if readers.is_empty()
        || !matches!(&item.body, ItemBody::ToolCall(t)
        if matches!(t.tool.kind, ToolKind::Subagent | ToolKind::Other) && t.input.is_some())
    {
        return None;
    }
    let id = sid.clone();
    let session = ctx
        .shared
        .db
        .rpc(move |s| async move { s.session(id).await })
        .await
        .ok()??;
    let agent = crate::server::session_agent::for_session(ctx.shared, &session)
        .await
        .ok()?;
    let reader = *readers.get(&agent.def.driver)?;
    let token = ctx
        .shared
        .db
        .rpc(move |s| async move { s.resume_token(sid).await })
        .await
        .ok()??;
    let item = item.clone();
    tokio::task::spawn_blocking(move || reader(&token, &agent.def.settings, &item))
        .await
        .ok()?
}

fn item_limits(ctx: &Ctx<'_>) -> FitLimits {
    let l = &ctx.shared.config.limits;
    FitLimits {
        tool: l.tool_content_bytes,
        text: l.item_text_bytes,
    }
}
