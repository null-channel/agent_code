//! New sessions: `session/create` and `session/fork`.
//!
//! Both open the driver session first, then store the session (and, for a
//! fork, copies of its turns and items) in one batch, then hand the open
//! driver to a new actor. If opening fails nothing is stored.

use std::collections::HashMap;
use std::sync::Arc;

use ac_driver_api::protocol::{DriverError, ResumeToken};
use ac_protocol::events::{EventPayload, SessionCreatedData};
use ac_protocol::methods::{SessionCreateParams, SessionForkParams, SessionForkResult};
use ac_protocol::model::{
    ForkOrigin, InPlaceWorkspace, Item, Project, Request, RequestStatus, Session, SessionConfig,
    SessionStatus, SessionSummary, Turn, TurnStatus, Usage, Workspace, WorkspaceMode,
    WorkspaceSpec,
};
use ac_protocol::{ErrorObject, ItemId, RequestId, SessionId, Timestamp, TurnId};
use ac_store::SessionBatch;

use super::Actor;
use super::link::{self, timed};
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
        c.options.extend(o.options);
    }
    c
}

/// Sets up the workspace a new session asks for.
async fn make_workspace(
    shared: &Arc<Shared>,
    project: &Project,
    sid: &SessionId,
    spec: Option<WorkspaceSpec>,
    same_as: Option<&Workspace>,
) -> Result<Workspace, ErrorObject> {
    let spec = match (spec, same_as) {
        (Some(s), _) => s,
        (None, Some(Workspace::Worktree(_))) => WorkspaceSpec {
            mode: WorkspaceMode::Worktree,
            ..WorkspaceSpec::default()
        },
        (None, Some(w)) => return Ok(w.clone()),
        (None, None) => WorkspaceSpec::default(),
    };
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

/// What a fork copies.
struct History {
    turns: Vec<Turn>,
    items: Vec<Item>,
    requests: Vec<Request>,
    /// New turn id by old turn id.
    map: HashMap<TurnId, TurnId>,
}

fn copy_request(
    mut r: Request,
    session: &SessionId,
    turn: TurnId,
    items: &HashMap<ItemId, ItemId>,
    now: Timestamp,
) -> Request {
    r.id = RequestId::generate();
    r.session_id = session.clone();
    r.turn_id = Some(turn);
    r.item_id = r.item_id.and_then(|i| items.get(&i).cloned());
    if r.status == RequestStatus::Open {
        r.status = RequestStatus::Expired;
        r.resolved_at = Some(now);
    }
    r
}

/// Extra operations for a new session's first batch (a fork's copies).
type BatchExtra = Box<dyn FnOnce(&mut SessionBatch) + Send>;

struct NewSession {
    session: Session,
    project: Project,
    agent: Arc<AgentEntry>,
    resume: Option<ResumeToken>,
    batch_extra: Option<BatchExtra>,
    next_index: u32,
    last_turn: Option<TurnId>,
    driver_turns: HashMap<TurnId, String>,
}

/// Removes a worktree the server just made for a session that will not
/// exist.
async fn cleanup(shared: &Arc<Shared>, project: &Project, ws: &Workspace) {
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
/// the worktree (if one was made) is removed and nothing is stored.
async fn launch(shared: &Arc<Shared>, n: NewSession) -> Result<Session, ErrorObject> {
    let NewSession {
        mut session,
        project,
        agent,
        resume,
        batch_extra,
        next_index,
        last_turn,
        driver_turns,
    } = n;
    let ctx = WorkspaceCtx {
        project: project.clone(),
        session_id: Some(session.id.clone()),
        path: session.workspace.path().unwrap_or(&project.root).to_owned(),
    };
    let opened = match link::open(shared, &agent, &ctx, session.config.clone(), resume).await {
        Ok(o) => o,
        Err(e) => {
            cleanup(shared, &project, &session.workspace).await;
            return Err(driver_error(&e));
        }
    };
    session.config = opened.ready.config.clone();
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
        opened.link,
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

fn blank_session(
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
    let pid = p.project_id.clone();
    let project = shared
        .db
        .rpc(move |s| async move { s.project(pid).await })
        .await?
        .ok_or_else(|| ErrorObject::not_found(p.project_id.as_str()))?;
    let agent = shared
        .agents
        .get(&p.agent_id)
        .ok_or_else(|| ErrorObject::not_found(p.agent_id.as_str()))?;
    let config = merge_config(&agent.def.default_config, p.config);
    let sid = SessionId::generate();
    let workspace = make_workspace(shared, &project, &sid, p.workspace, None).await?;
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
        },
    )
    .await
}

impl Actor {
    pub(super) async fn fork(
        &mut self,
        p: SessionForkParams,
    ) -> Result<SessionForkResult, ErrorObject> {
        if !self.session.capabilities.fork {
            return Err(ErrorObject::unsupported("fork"));
        }
        if self.turn.is_some() {
            return Err(ErrorObject::conflict("a turn is running"));
        }
        let agent = self
            .agent
            .clone()
            .ok_or_else(|| ErrorObject::invalid_state("the session's agent is not configured"))?;
        let sid = self.sid.clone();
        let turns = self
            .shared
            .db
            .rpc(move |s| async move { s.session_turns(sid).await })
            .await?;
        let latest = turns
            .iter()
            .rev()
            .find(|t| !t.is_rewound() && t.status != TurnStatus::Running);
        let at: Turn = match &p.turn_id {
            Some(id) => {
                let t = turns
                    .iter()
                    .find(|t| t.id == *id)
                    .ok_or_else(|| ErrorObject::not_found(id.as_str()))?;
                if t.is_rewound() {
                    return Err(ErrorObject::invalid_state("that turn was rewound"));
                }
                t.clone()
            }
            None => latest
                .cloned()
                .ok_or_else(|| ErrorObject::invalid_state("there is no completed turn to fork"))?,
        };
        let is_latest = latest.is_some_and(|l| l.id == at.id);
        let driver_at = self.driver_turns.get(&at.id).cloned();
        if driver_at.is_none() && !is_latest {
            return Err(ErrorObject::invalid_state(
                "the agent never named that turn, so it cannot be forked there",
            ));
        }
        self.ensure_driver().await?;
        let timeout = self.timeout();
        let token = match self.driver.as_mut() {
            Some(l) => timed(timeout, l.session.fork(driver_at.as_deref())).await,
            None => Err(DriverError::Crashed {
                message: "no driver session".into(),
            }),
        };
        let token = match token {
            Ok(t) => t,
            Err(e) => {
                if matches!(e, DriverError::Crashed { .. }) {
                    self.on_fatal(e.clone()).await;
                }
                return Err(driver_error(&e));
            }
        };
        let new_id = SessionId::generate();
        let workspace = make_workspace(
            &self.shared,
            &self.project,
            &new_id,
            p.workspace,
            Some(&self.session.workspace),
        )
        .await?;
        let title = p
            .title
            .or_else(|| self.session.title.as_ref().map(|t| format!("{t} (fork)")));
        let mut session = blank_session(
            new_id.clone(),
            &self.project,
            &agent,
            workspace,
            self.session.config.clone(),
            title,
            self.shared.now(),
        );
        session.forked_from = Some(ForkOrigin {
            session_id: self.sid.clone(),
            turn_id: at.id.clone(),
        });
        let copies = match self.copy_history(&turns, &at, &new_id).await {
            Ok(c) => c,
            Err(e) => {
                cleanup(&self.shared, &self.project, &session.workspace).await;
                return Err(e);
            }
        };
        // The forked conversation keeps the driver's turn ids.
        let driver_turns: HashMap<TurnId, String> = copies
            .map
            .iter()
            .filter_map(|(old, new)| self.driver_turns.get(old).map(|d| (new.clone(), d.clone())))
            .collect();
        let last_turn = copies
            .turns
            .iter()
            .rev()
            .find(|t| !t.is_rewound())
            .map(|t| t.id.clone());
        let ids = driver_turns.clone();
        let extra: BatchExtra = Box::new(move |b| {
            for t in copies.turns {
                b.put_turn(t);
            }
            for (tid, d) in ids {
                b.set_driver_turn_id(tid, Some(d));
            }
            for i in copies.items {
                b.put_item(i);
            }
            for r in copies.requests {
                b.put_request(r);
            }
        });
        let session = launch(
            &self.shared,
            NewSession {
                session,
                project: self.project.clone(),
                agent: agent.clone(),
                resume: Some(token),
                batch_extra: Some(extra),
                next_index: at.index + 1,
                last_turn,
                driver_turns,
            },
        )
        .await?;
        self.publish_feed(session_created(&session));
        self.shared.services.observer.fork(&agent.def.driver);
        Ok(SessionForkResult { session })
    }

    /// Copies of the turns up to `at` (rewound ones included), their
    /// finished items and their requests, with new ids, for a fork. A
    /// request still open is copied as expired: the fork's driver session
    /// does not hold it.
    async fn copy_history(
        &mut self,
        turns: &[Turn],
        at: &Turn,
        new_session: &SessionId,
    ) -> Result<History, ErrorObject> {
        let mut out_turns = Vec::new();
        let mut out_items = Vec::new();
        let mut map = HashMap::new();
        let mut item_map: HashMap<ItemId, ItemId> = HashMap::new();
        for t in turns.iter().filter(|t| t.index <= at.index) {
            let new_tid = TurnId::generate();
            map.insert(t.id.clone(), new_tid.clone());
            let mut copy = t.clone();
            copy.id = new_tid.clone();
            copy.session_id = new_session.clone();
            out_turns.push(copy);
            let old = t.id.clone();
            let items = self
                .shared
                .db
                .rpc(move |s| async move { s.turn_items(old).await })
                .await?;
            for mut item in items.into_iter().filter(|i| i.status.is_final()) {
                let new_iid = ItemId::generate();
                item_map.insert(item.id.clone(), new_iid.clone());
                item.id = new_iid;
                item.turn_id = new_tid.clone();
                item.parent_id = item.parent_id.and_then(|p| item_map.get(&p).cloned());
                out_items.push(item);
            }
        }
        let sid = self.sid.clone();
        let all = self
            .shared
            .db
            .rpc(move |s| async move {
                let w = ac_store::Window {
                    turns: u32::MAX,
                    max_bytes: u64::MAX,
                    images: ac_store::ImageData::Omit,
                };
                Ok(s.snapshot(sid, w).await?.requests)
            })
            .await?;
        let now = self.shared.now();
        let out_requests = all
            .into_iter()
            .filter_map(|r| {
                let tid = map.get(r.turn_id.as_ref()?)?.clone();
                Some(copy_request(r, new_session, tid, &item_map, now))
            })
            .collect();
        Ok(History {
            turns: out_turns,
            items: out_items,
            requests: out_requests,
            map,
        })
    }
}
