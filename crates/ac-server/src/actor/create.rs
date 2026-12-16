//! New sessions: `session/create`, and what `session/fork` (in
//! [`super::fork`]) shares with it.
//!
//! Both open the driver session first, then store the session (and, for a
//! fork, copies of its turns and items) in one batch, then hand the open
//! driver to a new actor. If opening fails nothing is stored.

use std::collections::HashMap;
use std::sync::Arc;

use ac_driver_api::protocol::ResumeToken;
use ac_protocol::events::{EventPayload, SessionCreatedData};
use ac_protocol::methods::SessionCreateParams;
use ac_protocol::model::{
    InPlaceWorkspace, Project, Session, SessionConfig, SessionStatus, SessionSummary, Usage,
    Workspace, WorkspaceMode, WorkspaceSpec,
};
use ac_protocol::{ErrorObject, ProjectId, SessionId, Timestamp, TurnId};
use ac_store::SessionBatch;

use super::Actor;
use super::link;
use crate::error::driver_error;
use crate::server::Shared;
use crate::server::agents::AgentEntry;
use crate::services::WorkspaceCtx;

/// Overlays `over` on `base`, member by member.
fn merge_config(base: &SessionConfig, over: Option<SessionConfig>) -> SessionConfig {
    let mut c = base.clone();
    if let Some(o) = over {
        if o.model.is_some() {
            c.model = o.model;
        }
        if o.effort.is_some() {
            c.effort = o.effort;
        }
        if o.permission_mode.is_some() {
            c.permission_mode = o.permission_mode;
        }
        if o.auto_push.is_some() {
            c.auto_push = o.auto_push;
        }
        c.options.extend(o.options);
    }
    c
}

/// Sets up the workspace a new session asks for (in place by default).
pub(super) async fn make_workspace(
    shared: &Arc<Shared>,
    project: &Project,
    sid: &SessionId,
    spec: Option<WorkspaceSpec>,
) -> Result<Workspace, ErrorObject> {
    let spec = spec.unwrap_or_default();
    match spec.mode {
        WorkspaceMode::InPlace => Ok(Workspace::InPlace(InPlaceWorkspace {
            path: project.root.clone(),
        })),
        WorkspaceMode::Worktree => shared
            .services
            .workspace
            .create_worktree(project, sid, &spec)
            .await
            .map_err(|e| e.to_error_object()),
        WorkspaceMode::Unknown(m) => Err(ErrorObject::invalid_param(
            "workspace.mode",
            format!("unknown workspace mode `{m}`"),
        )),
    }
}

/// Extra operations for a new session's first batch (a fork's copies).
pub(super) type BatchExtra = Box<dyn FnOnce(&mut SessionBatch) + Send>;

/// A session about to be stored and started.
pub(super) struct NewSession {
    pub session: Session,
    pub project: Project,
    pub agent: Arc<AgentEntry>,
    pub resume: Option<ResumeToken>,
    pub batch_extra: Option<BatchExtra>,
    pub next_index: u32,
    pub last_turn: Option<TurnId>,
    pub driver_turns: HashMap<TurnId, String>,
    /// The project whose own agent this is: the session is bound to that
    /// project's trust (see `crate::server::bindings`).
    pub bind_to: Option<ProjectId>,
}

/// Removes a worktree the server just made for a session that will not
/// exist.
pub(super) async fn cleanup(shared: &Arc<Shared>, project: &Project, ws: &Workspace) {
    if let Workspace::Worktree(_) = ws
        && let Err(e) = shared
            .services
            .workspace
            .remove_worktree(project, ws, true)
            .await
    {
        tracing::warn!(error = %e, "removing a worktree after a failed create");
    }
}

/// The `session.created` feed event for a new session. Published by the
/// caller after the response that returns the session.
pub(crate) fn session_created(session: &Session) -> EventPayload {
    EventPayload::SessionCreated(SessionCreatedData {
        session: SessionSummary::from(session),
    })
}

/// Opens the driver, stores the session and starts its actor. On failure
/// the worktree (if one was made) is removed and nothing is stored. A
/// session on a project's own agent is bound to the project first, so it is
/// never stored unbound.
pub(super) async fn launch(shared: &Arc<Shared>, n: NewSession) -> Result<Session, ErrorObject> {
    let sid = n.session.id.clone();
    let bound = n.bind_to.clone();
    if let Some(pid) = &bound {
        shared.bindings.bind(&shared.db, &sid, pid).await?;
    }
    let r = start(shared, n).await;
    if r.is_err()
        && bound.is_some()
        && let Err(e) = shared.bindings.unbind(&shared.db, &sid).await
    {
        tracing::warn!(error = %e.message, "forgetting a session that was not created");
    }
    r
}

async fn start(shared: &Arc<Shared>, n: NewSession) -> Result<Session, ErrorObject> {
    let NewSession {
        mut session,
        project,
        agent,
        resume,
        batch_extra,
        next_index,
        last_turn,
        driver_turns,
        bind_to,
    } = n;
    let ctx = WorkspaceCtx {
        project: project.clone(),
        session_id: Some(session.id.clone()),
        path: session.workspace.path().unwrap_or(&project.root).to_owned(),
    };
    let title = session.title.clone();
    let opened = match link::open(shared, &agent, &ctx, session.config.clone(), resume, title).await
    {
        Ok(o) => o,
        Err(e) => {
            cleanup(shared, &project, &session.workspace).await;
            return Err(driver_error(&e));
        }
    };
    // Trust may have been withdrawn while the driver opened: a driver
    // session on the project's own agent must not outlive that.
    if bind_to.is_some() {
        let now = crate::server::session_agent::current_project(shared, &project.id).await;
        let refused = match now {
            Ok(p) if p.trusted => None,
            Ok(p) => Some(crate::server::session_agent::not_trusted_for_create(
                &p,
                &agent.def.id,
            )),
            Err(e) => Some(e),
        };
        if let Some(e) = refused {
            opened
                .link
                .close(shared.config.limits.driver_call_timeout)
                .await;
            cleanup(shared, &project, &session.workspace).await;
            return Err(e);
        }
    }
    // What the driver reports, with the server's own settings kept.
    let auto_push = session.config.auto_push;
    session.config = opened.ready.config.clone();
    session.config.auto_push = auto_push;
    session.capabilities = opened.capabilities.clone();
    let mut batch = SessionBatch::create(session.clone());
    batch.set_resume_token(opened.ready.resume_token.clone());
    if let Some(extra) = batch_extra {
        extra(&mut batch);
    }
    let committed = shared
        .db
        .rpc(move |s| async move { s.commit(batch).await })
        .await;
    let committed = match committed {
        Ok(c) => c,
        Err(e) => {
            opened
                .link
                .close(shared.config.limits.driver_call_timeout)
                .await;
            cleanup(shared, &project, &session.workspace).await;
            return Err(e);
        }
    };
    let session = committed.session;
    let worktree = matches!(session.workspace, Workspace::Worktree(_));
    let (actor, tx) = Actor::with_driver(
        shared,
        session.clone(),
        project,
        (agent.clone(), opened.link),
        next_index,
        last_turn,
        driver_turns,
    );
    if shared.hub.install(actor, tx).is_err() {
        return Err(ErrorObject::internal("session id collision"));
    }
    let observer = &shared.services.observer;
    observer.session_started(&agent.def.driver);
    if worktree {
        observer.worktree_session(&agent.def.driver);
    }
    Ok(session)
}

/// A new session with no history.
pub(super) fn blank_session(
    id: SessionId,
    project: &Project,
    agent: &AgentEntry,
    workspace: Workspace,
    config: SessionConfig,
    title: Option<String>,
    now: Timestamp,
) -> Session {
    Session {
        id,
        project_id: project.id.clone(),
        agent_id: agent.def.id.clone(),
        title,
        status: SessionStatus::Idle,
        archived: false,
        workspace,
        config,
        capabilities: Default::default(),
        usage: Usage::default(),
        last_seq: 0,
        error: None,
        rate_limit: None,
        forked_from: None,
        created_at: now,
        updated_at: now,
    }
}

/// `session/create`.
pub(crate) async fn create_session(
    shared: &Arc<Shared>,
    p: SessionCreateParams,
) -> Result<Session, ErrorObject> {
    let questions = crate::questions::is_questions(&p.project_id);
    if !questions
        && p.workspace
            .as_ref()
            .is_some_and(|w| w.mode.as_str() == crate::questions::MODE)
    {
        return Err(ErrorObject::invalid_param(
            "workspace",
            "Questions cannot use a project",
        ));
    }
    let sid = SessionId::generate();
    let (project, agent, bind_to, workspace, config) = if questions {
        if !p.workspace.as_ref().is_some_and(|w| {
            w.mode.as_str() == crate::questions::MODE && w.branch.is_none() && w.base_ref.is_none()
        }) {
            return Err(ErrorObject::invalid_param(
                "workspace",
                "Questions has no working directory",
            ));
        }
        let agent = shared
            .agents
            .get(&p.agent_id)
            .filter(|a| crate::questions::supports(shared, a))
            .ok_or_else(|| ErrorObject::unsupported("questions"))?;
        let mut config = p.config.unwrap_or_default();
        crate::questions::check_config(&config)?;
        config.model = config
            .model
            .or_else(|| agent.def.default_config.model.clone());
        config.effort = config
            .effort
            .or_else(|| agent.def.default_config.effort.clone());
        let project = crate::questions::project(shared, p.project_id).await?;
        (project, agent, None, crate::questions::workspace(), config)
    } else {
        let project = crate::server::session_agent::settled_project(shared, &p.project_id)
            .await?
            .ok_or_else(|| ErrorObject::not_found(p.project_id.as_str()))?;
        let (agent, own) =
            crate::server::session_agent::for_new_session(shared, &project, &p.agent_id).await?;
        let bind_to = own.then(|| project.id.clone());
        let config = merge_config(&agent.def.default_config, p.config);
        if config
            .permission_mode
            .as_ref()
            .is_some_and(|m| m.as_str() == crate::questions::MODE)
        {
            return Err(ErrorObject::invalid_param(
                "permission_mode",
                "Start a separate Questions session instead",
            ));
        }
        // Choice 6 of docs/machines-and-git.md: bring the checkout up to date
        // first, so a worktree branches from what the remote has. Never fails
        // the session.
        crate::services::remote::fetch_before_session(shared, &project).await;
        let workspace = make_workspace(shared, &project, &sid, p.workspace).await?;
        (project, agent, bind_to, workspace, config)
    };
    let session = blank_session(
        sid,
        &project,
        &agent,
        workspace,
        config,
        p.title,
        shared.now(),
    );
    launch(
        shared,
        NewSession {
            session,
            project,
            agent,
            resume: None,
            batch_extra: None,
            next_index: 0,
            last_turn: None,
            driver_turns: HashMap::new(),
            bind_to,
        },
    )
    .await
}
