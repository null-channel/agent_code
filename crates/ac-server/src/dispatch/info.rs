//! `server/*`, `agent/*` and `usage/*` (`project/*` is in
//! [`super::projects`]).

use std::sync::Arc;

use ac_protocol::events::{AgentChangedData, EventPayload};
use ac_protocol::methods::{
    AgentListParams, AgentListResult, AgentProbeParams, AgentProbeResult, ServerInfoResult,
    ServerSubscribeResult, ServerUnsubscribeResult, UsageSummaryParams, UsageTurnsParams,
};
use ac_protocol::model::{AgentOrigin, Scope};
use ac_protocol::{ErrorObject, PROTOCOL_VERSION, ProjectId};

use super::{Ctx, Reply, ok};
use crate::server::agents::AgentEntry;

pub(super) fn server_info(ctx: &mut Ctx<'_>) -> Result<Reply, ErrorObject> {
    let c = &ctx.shared.config;
    ok(ServerInfoResult {
        server: c.identity.clone(),
        protocol: PROTOCOL_VERSION,
        data_dir: c.data_dir.clone(),
        config_dir: c.config_dir.clone(),
        transports: c.transports.clone(),
        started_at: ctx.shared.started_at,
    })
}

pub(super) fn server_subscribe(ctx: &mut Ctx<'_>) -> Result<Reply, ErrorObject> {
    ctx.shared.feed.subscribe(ctx.conn.id, ctx.out.clone());
    ok(ServerSubscribeResult {})
}

pub(super) fn server_unsubscribe(ctx: &mut Ctx<'_>) -> Result<Reply, ErrorObject> {
    ctx.shared.feed.unsubscribe(ctx.conn.id);
    ok(ServerUnsubscribeResult {})
}

/// The agents as `project` sees them (a trusted project's own agents
/// included), or the server's agents when no project is named.
async fn agents_for(
    ctx: &Ctx<'_>,
    project: Option<ProjectId>,
) -> Result<Vec<Arc<AgentEntry>>, ErrorObject> {
    let Some(pid) = project else {
        return Ok(ctx.shared.agents.all());
    };
    if crate::questions::is_questions(&pid) {
        return Ok(ctx
            .shared
            .agents
            .all()
            .iter()
            .filter(|entry| crate::questions::supports(ctx.shared, entry))
            .cloned()
            .collect());
    }
    let project = crate::server::session_agent::settled_project(ctx.shared, &pid)
        .await?
        .ok_or_else(|| ErrorObject::not_found(pid.as_str()))?;
    Ok(ctx
        .shared
        .projects
        .view(&ctx.shared.agents, &project)
        .await
        .list())
}

pub(super) async fn agent_list(
    ctx: &mut Ctx<'_>,
    p: AgentListParams,
) -> Result<Reply, ErrorObject> {
    let agents = agents_for(ctx, p.project_id)
        .await?
        .iter()
        .map(|e| match &ctx.shared.local_models {
            Some(editor) => editor.listed_agent(e, ctx.shared),
            None => e.info(),
        })
        .collect();
    ok(AgentListResult { agents })
}

pub(super) async fn agent_probe(
    ctx: &mut Ctx<'_>,
    p: AgentProbeParams,
) -> Result<Reply, ErrorObject> {
    // A sandboxed probe can exercise a project's credential grants.
    let restricted = p
        .project_id
        .as_ref()
        .is_some_and(|id| ctx.shared.projects.restricted.contains_key(id));
    let entry = agents_for(ctx, p.project_id)
        .await?
        .into_iter()
        .find(|e| e.def.id == p.agent_id)
        .ok_or_else(|| ErrorObject::not_found(p.agent_id.as_str()))?;
    // Probing a project's own agent starts a program its files name: more
    // than the method's `read` scope allows on its own.
    if (entry.def.origin == AgentOrigin::Project || restricted)
        && !ctx.conn.scopes.contains(&Scope::Operate)
    {
        return Err(ErrorObject::forbidden(Scope::Operate));
    }
    let timeout = ctx.shared.config.limits.probe_timeout;
    let (agent, changed) = entry.probe_for_client(ctx.shared.now(), timeout).await;
    // A project's agent is announced only to those who ask with the
    // project (as is the server's agent probed in a project's root); the
    // feed carries the server's agents.
    if changed && entry.is_servers_own() && ctx.shared.agents.current(&entry) {
        ctx.shared
            .feed
            .publish(EventPayload::AgentChanged(AgentChangedData {
                agent: agent.clone(),
            }));
    }
    ok(AgentProbeResult { agent })
}

pub(super) async fn usage_summary(
    ctx: &mut Ctx<'_>,
    p: UsageSummaryParams,
) -> Result<Reply, ErrorObject> {
    let q = ctx.shared.usage.clone();
    ok(ctx
        .shared
        .db
        .rpc(move |_| async move { q.summary(p).await.map_err(usage_error) })
        .await?)
}

pub(super) async fn usage_turns(
    ctx: &mut Ctx<'_>,
    p: UsageTurnsParams,
) -> Result<Reply, ErrorObject> {
    let q = ctx.shared.usage.clone();
    ok(ctx
        .shared
        .db
        .rpc(move |_| async move { q.turns(p).await.map_err(usage_error) })
        .await?)
}

fn usage_error(e: ac_usage::Error) -> ac_store::Error {
    match e {
        ac_usage::Error::Store(s) => s,
        other => ac_store::Error::Internal(other.to_string()),
    }
}
