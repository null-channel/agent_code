//! `server/*`, `agent/*`, `project/*` and `usage/*`.

use std::path::Path;

use ac_protocol::events::{AgentChangedData, EventPayload, ProjectChangedData};
use ac_protocol::methods::{
    AgentListResult, AgentProbeParams, AgentProbeResult, ProjectAddParams, ProjectAddResult,
    ProjectListResult, ProjectRemoveParams, ProjectRemoveResult, ServerInfoResult,
    ServerSubscribeResult, ServerUnsubscribeResult, UsageSummaryParams, UsageTurnsParams,
};
use ac_protocol::model::Project;
use ac_protocol::{ErrorObject, PROTOCOL_VERSION, ProjectId};

use super::{Ctx, Reply, ok};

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

pub(super) fn agent_list(ctx: &mut Ctx<'_>) -> Result<Reply, ErrorObject> {
    let agents = ctx.shared.agents.all().iter().map(|e| e.info()).collect();
    ok(AgentListResult { agents })
}

pub(super) async fn agent_probe(
    ctx: &mut Ctx<'_>,
    p: AgentProbeParams,
) -> Result<Reply, ErrorObject> {
    let entry = ctx
        .shared
        .agents
        .get(&p.agent_id)
        .ok_or_else(|| ErrorObject::not_found(p.agent_id.as_str()))?;
    let timeout = ctx.shared.config.limits.probe_timeout;
    let (agent, changed) = entry.probe_for_client(ctx.shared.now(), timeout).await;
    if changed {
        ctx.shared
            .feed
            .publish(EventPayload::AgentChanged(AgentChangedData {
                agent: agent.clone(),
            }));
    }
    ok(AgentProbeResult { agent })
}

pub(super) async fn project_list(ctx: &mut Ctx<'_>) -> Result<Reply, ErrorObject> {
    let mut projects = ctx
        .shared
        .db
        .rpc(|s| async move { s.projects().await })
        .await?;
    projects.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    ok(ProjectListResult { projects })
}

pub(super) async fn project_add(
    ctx: &mut Ctx<'_>,
    p: ProjectAddParams,
) -> Result<Reply, ErrorObject> {
    let facts = ctx
        .shared
        .services
        .workspace
        .inspect_project(&p.root)
        .await
        .map_err(|e| match e {
            crate::services::WorkspaceError::NotFound(_)
            | crate::services::WorkspaceError::InvalidPath { .. } => ErrorObject::invalid_param(
                "root",
                format!("`{}` is not an absolute path to a directory", p.root),
            ),
            other => other.to_error_object(),
        })?;
    let root = facts.root.clone();
    let existing = ctx
        .shared
        .db
        .rpc(move |s| async move { s.project_by_root(root).await })
        .await?;
    if let Some(project) = existing {
        return ok(ProjectAddResult { project });
    }
    let name = p.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
        Path::new(&facts.root)
            .file_name()
            .map_or_else(|| facts.root.clone(), |n| n.to_string_lossy().into_owned())
    });
    let project = Project {
        id: ProjectId::generate(),
        root: facts.root,
        name,
        git: facts.git,
        created_at: ctx.shared.now(),
        // A new project is untrusted (the store enforces it). The server
        // package computes `local_config` from the root's `.agentcode/` next.
        trusted: false,
        local_config: false,
    };
    let stored = project.clone();
    ctx.shared
        .db
        .rpc(move |s| async move { s.insert_project(stored).await })
        .await?;
    ctx.shared
        .feed
        .publish(EventPayload::ProjectChanged(ProjectChangedData {
            project: project.clone(),
            removed: false,
        }));
    ok(ProjectAddResult { project })
}

pub(super) async fn project_remove(
    ctx: &mut Ctx<'_>,
    p: ProjectRemoveParams,
) -> Result<Reply, ErrorObject> {
    let id = p.project_id.clone();
    let removed = ctx
        .shared
        .db
        .rpc(move |s| async move { s.remove_project(id).await })
        .await?
        .ok_or_else(|| ErrorObject::not_found(p.project_id.as_str()))?;
    ctx.shared
        .feed
        .publish(EventPayload::ProjectChanged(ProjectChangedData {
            project: removed,
            removed: true,
        }));
    ok(ProjectRemoveResult {})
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
