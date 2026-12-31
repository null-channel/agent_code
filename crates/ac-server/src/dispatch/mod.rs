//! Method dispatch (protocol.md sections 3 and 6).
//!
//! Every request is checked in this order: `initialize` first (anything else
//! before it is `unauthenticated` and closes the connection, except
//! `auth/pair/redeem`); the params parse into a typed [`ClientCall`]
//! (unknown methods are `method_not_found`); the connection holds the
//! method's scope, by exact membership; a mutating call with an
//! `idempotency_key` goes through [`idempotency`] (only once the connection
//! is initialized: nothing an unauthenticated peer sends is stored on its
//! say-so, and a key longer than [`idempotency::MAX_KEY_BYTES`] is
//! `invalid_params` before the store is touched). Then one exhaustive
//! `match` on the call runs its handler, so a method added to the protocol
//! does not compile until it is handled here.

pub(crate) mod auth;
pub(crate) mod idempotency;
mod info;
mod machines;
pub(crate) mod pairing;
pub(crate) mod project_create;
mod project_preview;
mod project_sandbox;
mod projects;
mod push;
mod sessions;
mod sync;
mod workspace;

use std::sync::Arc;

use ac_protocol::methods::{PingResult, client_method};
use ac_protocol::model::{RequiredScope, Scope};
use ac_protocol::{ClientCall, ErrorObject, RpcId, RpcRequest, RpcResponse};
use serde::Serialize;
use serde_json::Value;

use crate::actor::{Command, Responder};
use crate::conn::ConnState;
use crate::conn::outbound::Outbound;
use crate::server::Shared;

/// What a handler produced.
pub(crate) enum Reply {
    /// The result to send.
    Value(Value),
    /// The handler already queued the response (`session/subscribe`, whose
    /// response must precede the session's live events).
    Sent,
    /// The session actor already queued the response, before the events
    /// the call caused; this is what it sent (for idempotency records).
    Pushed(Result<Value, ErrorObject>),
}

/// Runs a call on the session's actor, which answers it on this
/// connection before publishing what it caused.
pub(crate) async fn via_actor(
    ctx: &Ctx<'_>,
    sid: &ac_protocol::SessionId,
    make: impl FnOnce(Responder) -> Command,
) -> Result<Reply, ErrorObject> {
    let (responder, rx) = Responder::new(ctx.out.clone(), ctx.id.clone());
    crate::hub::send(ctx.shared, sid, make(responder)).await?;
    match crate::probes::profile_future!(crate::profile::ACTOR_REPLY, rx) {
        Ok(r) => Ok(Reply::Pushed(r)),
        // Dropped unanswered: nothing was queued, so the caller answers.
        Err(_) => Err(ErrorObject::internal(
            "the session stopped before answering",
        )),
    }
}

/// Serialises a typed result.
pub(crate) fn ok<T: Serialize>(v: T) -> Result<Reply, ErrorObject> {
    serde_json::to_value(v)
        .map(Reply::Value)
        .map_err(|e| ErrorObject::internal(format!("cannot encode result: {e}")))
}

/// What a handler may use.
pub(crate) struct Ctx<'a> {
    pub shared: &'a Arc<Shared>,
    pub conn: &'a mut ConnState,
    pub out: &'a Arc<Outbound>,
    pub id: RpcId,
}

/// Handles one request and queues its response.
pub(crate) async fn handle(
    shared: &Arc<Shared>,
    conn: &mut ConnState,
    out: &Arc<Outbound>,
    req: RpcRequest,
) {
    let id = req.id.clone();
    if !conn.initialized && !client_method(&req.method).is_some_and(|m| m.before_initialize) {
        out.push_response(RpcResponse::error(
            Some(id),
            ErrorObject::unauthenticated("the first message must be `initialize`"),
        ));
        conn.close = true;
        return;
    }
    if conn
        .token_expires
        .is_some_and(|x| x <= shared.services.clock.now())
    {
        out.push_response(RpcResponse::error(
            Some(id),
            ErrorObject::unauthenticated("the token has expired"),
        ));
        conn.close = true;
        return;
    }
    let raw = params_value(req.params.clone());
    // CONTRACT: these server-local methods check admin scope and use a revision
    // for writes. Never forward user configuration through the relay.
    let local_models = shared.local_models.is_some()
        && crate::local_models::METHODS.contains(&req.method.as_str());
    let secrets = crate::vault::METHODS.contains(&req.method.as_str());
    let sandbox = project_sandbox::METHODS.contains(&req.method.as_str());
    let editor = shared.config.workflow_editor
        && (secrets
            || sandbox
            || local_models
            || crate::workflows::editor::METHODS.contains(&req.method.as_str()));
    if editor || req.method == project_create::GITHUB_OWNERS || req.method == sessions::MOVE {
        let ctx = Ctx {
            shared,
            conn,
            out,
            id: id.clone(),
        };
        let result = if req.method == sessions::MOVE {
            sessions::move_session(&ctx, raw).await
        } else if req.method == project_create::GITHUB_OWNERS {
            project_create::github_owners(&ctx, &raw).await
        } else if secrets {
            crate::vault::handle(&ctx, &req.method, raw).await
        } else if sandbox {
            project_sandbox::handle(&ctx, &req.method, raw).await
        } else if local_models {
            crate::local_models::handle(&ctx, &req.method, raw).await
        } else {
            crate::workflows::editor::handle(&ctx, &req.method, raw).await
        };
        match result {
            Ok(Reply::Value(v)) => {
                out.push_response(RpcResponse::success(id, v));
            }
            Ok(Reply::Sent | Reply::Pushed(_)) => {}
            Err(e) => {
                out.push_response(RpcResponse::error(Some(id), e));
            }
        }
        return;
    }
    let call = match ClientCall::parse(&req.method, req.params) {
        Ok(c) => c,
        Err(e) => {
            out.push_response(RpcResponse::error(Some(id), e));
            return;
        }
    };
    let info = call.info();
    if !matches!(info.scope, RequiredScope::None | RequiredScope::Any)
        && !info.scope.is_satisfied_by(&conn.scopes)
        && let Some(scope) = info.scope.scope()
    {
        out.push_response(RpcResponse::error(Some(id), ErrorObject::forbidden(scope)));
        return;
    }
    // Check sandbox expansions before routing. A remote machine sees
    // the relay's scopes, which may exceed the original caller's.
    if let ClientCall::RequestRespond(p) = &call
        && crate::config::nono::access::is_approval(&p.resolution)
        && !conn.scopes.contains(&Scope::Admin)
    {
        out.push_response(RpcResponse::error(
            Some(id),
            ErrorObject::forbidden(Scope::Admin),
        ));
        return;
    }
    // A call for another machine is passed on as it came, before the local
    // handlers and the local idempotency record.
    if let Some(outcome) =
        crate::relay::route::route(shared, conn, out, &id, &req.method, &raw).await
    {
        match outcome {
            Ok(Reply::Value(v)) => {
                out.push_response(RpcResponse::success(id, v));
            }
            Ok(Reply::Sent | Reply::Pushed(_)) => {}
            Err(e) => {
                out.push_response(RpcResponse::error(Some(id), e));
            }
        }
        return;
    }
    let mut ctx = Ctx {
        shared,
        conn,
        out,
        id: id.clone(),
    };
    let key = call.idempotency_key().map(str::to_owned);
    if let Some(k) = &key
        && k.len() > idempotency::MAX_KEY_BYTES
    {
        out.push_response(RpcResponse::error(
            Some(id),
            ErrorObject::invalid_param(
                "idempotency_key",
                format!("longer than {} bytes", idempotency::MAX_KEY_BYTES),
            ),
        ));
        return;
    }
    // Before `initialize` (`auth/pair/redeem`) the key is ignored: records
    // would let a peer without a token grow the database, and a pairing
    // code works once anyway.
    let outcome = match (info.mutating && ctx.conn.initialized, key) {
        (true, Some(key)) => idempotency::run_keyed(&mut ctx, key, raw, call).await,
        _ => run(&mut ctx, call, &raw).await,
    };
    match outcome {
        Ok(Reply::Value(v)) => {
            out.push_response(RpcResponse::success(id, v));
        }
        Ok(Reply::Sent | Reply::Pushed(_)) => {}
        Err(e) => {
            out.push_response(RpcResponse::error(Some(id), e));
        }
    }
}

/// Params as the idempotency digest sees them: absent, `null` and `[]` are
/// all `{}`.
fn params_value(p: Option<Value>) -> Value {
    match p {
        None | Some(Value::Null) => Value::Object(Default::default()),
        Some(Value::Array(a)) if a.is_empty() => Value::Object(Default::default()),
        Some(v) => v,
    }
}

/// Runs the handler for a parsed call. A result too large for one message
/// becomes `invalid_params` asking the caller to narrow the request
/// (handlers that can cut a result short, with a field saying so, already
/// did).
pub(crate) async fn run(
    ctx: &mut Ctx<'_>,
    call: ClientCall,
    params: &Value,
) -> Result<Reply, ErrorObject> {
    match run_call(ctx, call, params).await? {
        Reply::Value(v) if !crate::fit::fits_in_response(&v) => {
            tracing::warn!("a result over the message size limit");
            Err(ErrorObject::invalid_params(
                "the result is too large to send in one message; narrow the request",
            ))
        }
        r => Ok(r),
    }
}

async fn run_call(
    ctx: &mut Ctx<'_>,
    call: ClientCall,
    params: &Value,
) -> Result<Reply, ErrorObject> {
    match call {
        ClientCall::Initialize(p) => auth::initialize(ctx, p).await,
        ClientCall::Ping(_) => ok(PingResult {}),
        ClientCall::ServerInfo(_) => info::server_info(ctx),
        ClientCall::ServerSubscribe(_) => info::server_subscribe(ctx),
        ClientCall::ServerUnsubscribe(_) => info::server_unsubscribe(ctx),
        ClientCall::AgentList(p) => info::agent_list(ctx, p).await,
        ClientCall::AgentProbe(p) => info::agent_probe(ctx, p).await,
        ClientCall::ProjectList(_) => projects::project_list(ctx).await,
        ClientCall::ProjectAdd(p) => projects::project_add(ctx, p).await,
        ClientCall::ProjectRemove(p) => projects::project_remove(ctx, p).await,
        ClientCall::ProjectTrust(p) => projects::project_trust(ctx, p).await,
        ClientCall::ProjectConfig(p) => projects::project_config(ctx, p).await,
        ClientCall::ProjectUpdate(p) => projects::project_update(ctx, p).await,
        ClientCall::ProjectReorder(p) => projects::project_reorder(ctx, p).await,
        ClientCall::ProjectBrowse(p) => projects::project_browse(ctx, p).await,
        ClientCall::ProjectCreate(p) => {
            project_create::create(ctx, p, params.get("github_owner")).await
        }
        ClientCall::SessionList(p) => sessions::list(ctx, p).await,
        ClientCall::SessionCreate(p) => sessions::create(ctx, p).await,
        ClientCall::SessionGet(p) => sessions::get(ctx, p).await,
        ClientCall::SessionUpdate(p) => sessions::update(ctx, p).await,
        ClientCall::SessionDelete(p) => sessions::delete(ctx, p).await,
        ClientCall::SessionFork(p) => sessions::fork(ctx, p).await,
        ClientCall::SessionSetConfig(p) => sessions::set_config(ctx, p).await,
        ClientCall::SessionSubscribe(p) => sync::subscribe(ctx, p).await,
        ClientCall::SessionUnsubscribe(p) => sync::unsubscribe(ctx, p),
        ClientCall::SessionItems(p) => sync::items(ctx, p).await,
        ClientCall::SessionItem(p) => sync::item(ctx, p).await,
        ClientCall::TurnStart(p) => sessions::turn_start(ctx, p).await,
        ClientCall::TurnSteer(p) => sessions::turn_steer(ctx, p).await,
        ClientCall::TurnInterrupt(p) => sessions::turn_interrupt(ctx, p).await,
        ClientCall::RequestRespond(p) => sessions::respond(ctx, p).await,
        ClientCall::WorkspaceDiff(p) => workspace::diff(ctx, p, params).await,
        ClientCall::WorkspaceRevert(p) => workspace::revert(ctx, p).await,
        ClientCall::WorkspaceStatus(p) => push::status(ctx, p).await,
        ClientCall::WorkspacePush(p) => push::push(ctx, p).await,
        ClientCall::WorkspacePullRequest(p) => push::pull_request(ctx, p).await,
        ClientCall::FsList(p) => workspace::fs_list(ctx, p).await,
        ClientCall::FsRead(p) => workspace::fs_read(ctx, p).await,
        ClientCall::FsSearch(p) => workspace::fs_search(ctx, p).await,
        ClientCall::MachineList(_) => machines::list(ctx).await,
        ClientCall::MachineAdd(p) => machines::add(ctx, p).await,
        ClientCall::MachineRemove(p) => machines::remove(ctx, p).await,
        ClientCall::MachineConnect(p) => machines::connect(ctx, p).await,
        ClientCall::UsageSummary(p) => info::usage_summary(ctx, p).await,
        ClientCall::UsageTurns(p) => info::usage_turns(ctx, p).await,
        ClientCall::TelemetryStatus(_) => ok(ctx.shared.services.telemetry.status().await?),
        ClientCall::TelemetryPreview(_) => ok(ctx.shared.services.telemetry.preview().await?),
        ClientCall::TelemetryLog(p) => ok(ctx.shared.services.telemetry.log(p).await?),
        ClientCall::TelemetrySet(p) => ok(ctx.shared.services.telemetry.set(p.enabled).await?),
        ClientCall::TelemetryResetId(_) => ok(ctx.shared.services.telemetry.reset_id().await?),
        ClientCall::AuthTokenCreate(p) => auth::token_create(ctx, p).await,
        ClientCall::AuthTokenList(_) => auth::token_list(ctx).await,
        ClientCall::AuthTokenRevoke(p) => auth::token_revoke(ctx, p).await,
        ClientCall::AuthPairStart(p) => auth::pair_start(ctx, p).await,
        ClientCall::AuthPairRedeem(p) => auth::pair_redeem(ctx, p).await,
    }
}
