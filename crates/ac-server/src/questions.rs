//! Text conversations with no workspace. The store requires a project FK,
//! so use one private row, never a user's project or a filesystem path.
//! CONTRACT: reserve prj_questions and the open workspace tag "questions"
//! until projectless sessions have a first-class representation.
use std::sync::Arc;

use ac_driver_api::protocol::{DriverError, OpenParams, ReadyEvent};
use ac_protocol::model::{
    Capabilities, ContentBlock, PermissionMode, Project, SessionConfig, Workspace,
};
use ac_protocol::{ErrorObject, ProjectId, UnknownVariant};

use crate::server::Shared;
use crate::server::agents::AgentEntry;

pub(crate) const MODE: &str = "questions";

pub(crate) fn is_questions(id: &ProjectId) -> bool {
    id.as_str() == "prj_questions"
}

pub(crate) fn require_workspace(id: &ProjectId) -> Result<(), ErrorObject> {
    if is_questions(id) {
        return Err(ErrorObject::unsupported("workspace"));
    }
    Ok(())
}

pub(crate) fn check_input(id: &ProjectId, input: &[ContentBlock]) -> Result<(), ErrorObject> {
    if is_questions(id) && input.iter().any(|b| !matches!(b, ContentBlock::Text(_))) {
        return Err(ErrorObject::invalid_param(
            "input",
            "Questions accepts only text",
        ));
    }
    Ok(())
}

/// Only explicitly registered drivers, never a project's agent or a
/// replacement bridge command. Rechecked when reopening after a restart.
pub(crate) fn supports(shared: &Shared, agent: &AgentEntry) -> bool {
    agent.scope.is_none()
        && shared.question_drivers.contains(&agent.def.driver)
        && !agent.def.settings.contains_key("command")
        && !agent.def.settings.contains_key("args")
        && !agent.def.settings.contains_key("env")
}

pub(crate) fn check_config(c: &SessionConfig) -> Result<(), ErrorObject> {
    if c.permission_mode.is_some() || c.auto_push == Some(true) || !c.options.is_empty() {
        return Err(ErrorObject::invalid_param(
            "config",
            "Questions accepts only model and effort",
        ));
    }
    Ok(())
}

pub(crate) fn workspace() -> Workspace {
    Workspace::Unknown(UnknownVariant {
        tag: MODE.into(),
        fields: Default::default(),
    })
}

pub(crate) async fn project(shared: &Arc<Shared>, id: ProjectId) -> Result<Project, ErrorObject> {
    let _guard = crate::probes::profile_async_lock!(ARRANGE, shared.arrange);
    let key = id.clone();
    if let Some(p) = shared
        .db
        .rpc(move |s| async move { s.project(key).await })
        .await?
    {
        return Ok(p);
    }
    let p = Project {
        id,
        root: "agentcode:questions".into(),
        name: "Questions".into(),
        git: false,
        created_at: shared.now(),
        trusted: false,
        local_config: false,
        archived: false,
        position: None,
        remote: None,
        machine_id: None,
    };
    let stored = p.clone();
    shared
        .db
        .rpc(move |s| async move { s.insert_project(stored).await })
        .await?;
    Ok(p)
}

/// Reapply isolation from the session's immutable project on every open.
/// No permission choice or provider-specific config option can lift it.
pub(crate) async fn prepare(
    shared: &Shared,
    agent: &AgentEntry,
    params: &mut OpenParams,
) -> Result<(), DriverError> {
    if !supports(shared, agent) {
        return Err(DriverError::Unsupported {
            capability: MODE.into(),
        });
    }
    params.config.permission_mode = Some(PermissionMode::parse(MODE));
    params.config.options.clear();
    // Some harnesses require a real working directory even with every
    // tool disabled. Never inherit the daemon's or a project's cwd.
    let dir = std::path::Path::new(&shared.config.data_dir).join("questions");
    if !dir.is_absolute() {
        return Err(DriverError::InvalidState {
            message: "Questions requires an absolute server data directory".into(),
        });
    }
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| DriverError::InvalidState {
            message: format!("Cannot prepare the Questions directory: {e}"),
        })?;
    params.cwd = dir.to_string_lossy().into_owned();
    params.mcp_servers.clear();
    params.system_prompt = None;
    Ok(())
}

pub(crate) fn acknowledged(ready: &ReadyEvent, opening: &Capabilities) -> bool {
    let caps = ready.capabilities.as_ref().unwrap_or(opening);
    ready
        .config
        .permission_mode
        .as_ref()
        .is_some_and(|m| m.as_str() == MODE)
        && caps.permission_modes.iter().all(|m| m.as_str() == MODE)
        && !caps.mcp_passthrough
        && !caps.subagents
        && !caps.images
        && !caps.fork
}
