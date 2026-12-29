//! Which agent a session runs on, given its project's trust.
//!
//! `session/create` in a trusted project may pick an agent the project's own
//! files define; that session is bound to the project ([`super::bindings`]).
//! Each time a session's driver session opens, its agent is looked up
//! again: a bound session only while the project is trusted and still
//! defines the agent, any other on the server's agent as it runs in the
//! project.

use std::sync::Arc;

use ac_protocol::model::{Project, Session};
use ac_protocol::{AgentId, ErrorObject, ProjectId};

use super::Shared;
use super::agents::AgentEntry;

/// How to trust a project, for error messages.
pub(crate) fn how_to_trust(project: &Project) -> String {
    format!(
        "review what it loads with `agentcode projects config {root}` and trust it with \
         `agentcode projects trust {root}` (project/trust)",
        root = project.root
    )
}

/// `session/create` with an agent only an untrusted project's files define.
pub(crate) fn not_trusted_for_create(project: &Project, id: &AgentId) -> ErrorObject {
    ErrorObject::invalid_state(format!(
        "agent `{id}` is defined by project `{name}`'s own configuration (.agentcode/), which \
         is not loaded because the project is not trusted; {how}",
        name = project.name,
        how = how_to_trust(project),
    ))
}

/// A bound session whose project is no longer trusted.
pub(crate) fn not_trusted_for_session(project: &Project, id: &AgentId) -> ErrorObject {
    ErrorObject::invalid_state(format!(
        "this session runs on agent `{id}` from project `{name}`'s own configuration \
         (.agentcode/), and the project is no longer trusted, so the session cannot start \
         another turn or reopen; {how}",
        name = project.name,
        how = how_to_trust(project),
    ))
}

/// The project as stored now.
pub(crate) async fn current_project(
    shared: &Arc<Shared>,
    id: &ProjectId,
) -> Result<Project, ErrorObject> {
    let pid = id.clone();
    shared
        .db
        .rpc(move |s| async move { s.project(pid).await })
        .await?
        .ok_or_else(|| ErrorObject::internal("the session's project is missing"))
}

/// The agent for a new session in `project`, and whether it is one the
/// project's own files define. An agent only an untrusted project defines
/// is refused, saying how to trust the project.
pub(crate) async fn for_new_session(
    shared: &Arc<Shared>,
    project: &Project,
    id: &AgentId,
) -> Result<(Arc<AgentEntry>, bool), ErrorObject> {
    let view = shared.projects.view(&shared.agents, project).await;
    if let Some(e) = view.project_agent(id) {
        return Ok((e, true));
    }
    if let Some(e) = view.global_agent(id) {
        return Ok((e, false));
    }
    if shared.projects.restricted.contains_key(&project.id) && shared.agents.get(id).is_some() {
        return Err(ErrorObject::invalid_state(format!(
            "agent `{id}` is unavailable under this project's nono policy. Choose an allowed agent with a sandboxable process driver"
        )));
    }
    if !project.trusted {
        let read = shared.projects.read(&shared.agents, &project.root).await;
        if read.agents.iter().any(|a| a.def.id == *id) {
            return Err(not_trusted_for_create(project, id));
        }
    }
    Err(ErrorObject::not_found(id.as_str()))
}

/// The project as stored once start-up repair is done with its interrupted
/// turns: a turn interrupted by a crash may have changed its own
/// configuration, and repair decides whether it stays trusted. Anything
/// that loads a project's configuration (or tells a driver whether the
/// project is trusted) reads the project through this. Not for repair
/// itself, which would wait for itself.
pub(crate) async fn settled_project(
    shared: &Arc<Shared>,
    id: &ProjectId,
) -> Result<Option<Project>, ErrorObject> {
    shared.projects.wait_repaired(id).await;
    let pid = id.clone();
    shared
        .db
        .rpc(move |s| async move { s.project(pid).await })
        .await
}

/// The agent a session's driver session opens with now.
pub(crate) async fn for_session(
    shared: &Arc<Shared>,
    session: &Session,
) -> Result<Arc<AgentEntry>, ErrorObject> {
    let project = settled_project(shared, &session.project_id)
        .await?
        .ok_or_else(|| ErrorObject::internal("the session's project is missing"))?;
    let id = &session.agent_id;
    if shared.bindings.is_bound(&shared.db, &session.id).await? {
        if !project.trusted {
            return Err(not_trusted_for_session(&project, id));
        }
        let view = shared.projects.view(&shared.agents, &project).await;
        return view.project_agent(id).ok_or_else(|| {
            ErrorObject::invalid_state(format!(
                "agent `{id}` is no longer defined by project `{}`'s own configuration \
                 (.agentcode/)",
                project.name
            ))
        });
    }
    let view = shared.projects.view(&shared.agents, &project).await;
    view.global_agent(id)
        .ok_or_else(|| ErrorObject::invalid_state(format!("agent `{id}` is no longer configured")))
}
