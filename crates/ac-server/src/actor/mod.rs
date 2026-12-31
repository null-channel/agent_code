//! The session actor: one task per live session, owning its driver session
//! (architecture.md section 6).
//!
//! For each durable change the actor applies the change to its in-memory
//! state, commits one [`ac_store::SessionBatch`], then publishes the
//! committed events; nothing is published that was not committed. Deltas and
//! item updates are kept in memory only and published as ephemeral events.
//!
//! Module map: [`link`] (the driver session and its events), [`publish`]
//! (commit, publish, status), [`answer`] (a command's response before the
//! events it caused), [`turns`], [`items`] and [`events`] (driver
//! events), [`watch`] (a turn changing its project's own configuration),
//! [`requests`], [`manage`] (config, update, delete, reopening the
//! driver), [`naming`] and [`title`] (automatic session titles), [`subscribe`] (sync), [`revert`], [`create`] (new sessions),
//! [`fork`] (forks, with shared checkpoints), [`push`] (pushing the
//! session's work, `auto_push`), [`recovery`] (repair after a crash) and
//! [`reload`] (after a failed commit).

mod answer;
pub(crate) mod create;
mod events;
mod fork;
mod items;
pub(crate) mod link;
mod manage;
mod move_session;
mod naming;
mod publish;
pub(crate) mod push;
pub(crate) mod recovery;
mod reload;
mod requests;
mod revert;
mod subscribe;
mod title;
mod trust;
mod turns;
mod watch;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ac_protocol::methods::{
    SessionForkParams, SessionSubscribeParams, WorkspacePullRequestParams, WorkspaceRevertParams,
};
use ac_protocol::model::{
    ConfigValue, ContentBlock, Item, Project, Request, Resolution, ResolvedBy, Session, Turn, Usage,
};
use ac_protocol::{ErrorObject, ItemId, ProjectId, RequestId, RpcId, SessionId, Timestamp, TurnId};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::conn::outbound::Outbound;
use crate::hub::ConnectionId;
use crate::server::Shared;
use crate::server::agents::AgentEntry;
use crate::server::memory::SessionNotes;
use crate::services::WorkspaceCtx;
use answer::Deferred;
pub(crate) use answer::Responder;
use link::DriverLink;

/// A reply channel.
pub(crate) type Reply<T> = oneshot::Sender<Result<T, ErrorObject>>;

/// A connection subscribed to a session.
pub(crate) struct Subscriber {
    pub conn: ConnectionId,
    pub outbound: Arc<Outbound>,
}

/// What a session actor can be asked to do. Commands that change the
/// session carry a [`Responder`]: the actor queues their response itself,
/// before any event they caused.
pub(crate) enum Command {
    Subscribe {
        sub: Subscriber,
        rpc_id: RpcId,
        params: SessionSubscribeParams,
    },
    Unsubscribe {
        conn: ConnectionId,
    },
    GetSession {
        reply: Reply<Session>,
    },
    WorkflowArchive {
        seq: u64,
        reply: Reply<()>,
    },
    AutoArchive {
        cutoff: Timestamp,
        reply: Reply<()>,
    },
    GetItem {
        item_id: ItemId,
        reply: Reply<Item>,
    },
    StartTurn {
        input: Vec<ContentBlock>,
        reply: Responder,
    },
    Steer {
        input: Vec<ContentBlock>,
        reply: Responder,
    },
    Interrupt {
        reply: Responder,
    },
    Respond {
        request_id: RequestId,
        resolution: Resolution,
        by: ResolvedBy,
        reply: Responder,
    },
    SetConfig {
        key: String,
        value: ConfigValue,
        reply: Responder,
    },
    Update {
        title: Option<String>,
        archived: Option<bool>,
        reply: Responder,
    },
    Move {
        from: ProjectId,
        to: ProjectId,
        reply: Responder,
    },
    Delete {
        reply: Responder,
    },
    Fork {
        params: SessionForkParams,
        reply: Responder,
    },
    Revert {
        params: WorkspaceRevertParams,
        reply: Responder,
    },
    /// `workspace/push`.
    Push {
        message: Option<String>,
        reply: Responder,
    },
    FinishWorkflow {
        seq: u64,
        message: String,
        reply: Responder,
    },
    /// `workspace/pull_request`.
    PullRequest {
        params: WorkspacePullRequestParams,
        reply: Responder,
    },
    Shutdown {
        reply: oneshot::Sender<()>,
    },
}

/// The running turn.
pub(crate) struct RunningTurn {
    pub turn: Turn,
    pub driver_turn: Option<String>,
    pub started: Instant,
    pub waiting_since: Option<Instant>,
    pub waiting: Duration,
    pub tool_calls: u64,
    pub usage: Option<Usage>,
    /// What the project's own configuration was as the turn started.
    pub config: Option<crate::server::trust::WatchGuard>,
}

/// An open request.
pub(crate) struct OpenRequest {
    pub request: Request,
    pub driver_id: Option<String>,
    pub access: Option<crate::config::nono::access::Grant>,
}

/// One live session.
pub(crate) struct Actor {
    shared: Arc<Shared>,
    sid: SessionId,
    generation: u64,
    rx: mpsc::Receiver<Command>,
    session: Session,
    project: Project,
    /// The agent the open driver session was opened with (looked up again
    /// each time it opens); before that, the server's agent with the id.
    agent: Option<Arc<AgentEntry>>,
    notes: Arc<Mutex<SessionNotes>>,
    /// Driver-local turn ids by turn id (stored with each turn).
    driver_turns: HashMap<TurnId, String>,
    driver: Option<DriverLink>,
    turn: Option<RunningTurn>,
    /// The most recent turn that has not been rewound.
    last_turn: Option<TurnId>,
    next_index: u32,
    /// Items in progress, by driver item id.
    items: HashMap<String, Item>,
    /// Every driver item id seen from the current driver session.
    item_ids: HashMap<String, ItemId>,
    requests: BTreeMap<RequestId, OpenRequest>,
    /// Driver request ids to server ids, for the current driver session.
    request_ids: HashMap<String, RequestId>,
    /// Item events that arrived when there was no turn to attach them to.
    held: Vec<ac_driver_api::protocol::DriverEvent>,
    subscribers: HashMap<ConnectionId, Arc<Outbound>>,
    /// A `restart_required` config change waits for the turn to end.
    restart_pending: bool,
    /// Why the driver failed, while the session shows `error`.
    error: Option<String>,
    stop: bool,
    /// Answered once the driver session is closed.
    shutdown: Vec<oneshot::Sender<()>>,
    /// A turn found running when the actor loaded, failed when the actor
    /// starts running (not in `load`: two racing loads must not both repair
    /// it, and only the installed actor runs).
    orphan: Option<Turn>,
    /// Events held while a command runs, published once it is answered.
    deferred: Option<Vec<Deferred>>,
    /// Automatic titles: whether the title is provisional (memory only).
    naming: naming::Naming,
}

impl Actor {
    pub(crate) fn sid(&self) -> &SessionId {
        &self.sid
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    fn ctx(&self) -> WorkspaceCtx {
        WorkspaceCtx {
            project: self.project.clone(),
            session_id: Some(self.sid.clone()),
            path: self
                .session
                .workspace
                .path()
                .unwrap_or(&self.project.root)
                .to_owned(),
        }
    }

    fn timeout(&self) -> Duration {
        self.shared.config.limits.driver_call_timeout
    }

    /// Loads a session from the store into a new actor (no driver open).
    pub(crate) async fn load(
        shared: &Arc<Shared>,
        sid: &SessionId,
    ) -> Result<(Actor, mpsc::Sender<Command>), ErrorObject> {
        let id = sid.clone();
        let (session, turns, next_index, open, ids) = shared
            .db
            .rpc(move |s| async move {
                let session =
                    s.session(id.clone())
                        .await?
                        .ok_or_else(|| ac_store::Error::NotFound {
                            kind: "session",
                            id: id.to_string(),
                        })?;
                let turns = s.session_turns(id.clone()).await?;
                let next = s.next_turn_index(id.clone()).await?;
                let open = s.open_requests(id.clone()).await?;
                let ids = s.driver_ids(id).await?;
                Ok((session, turns, next, open, ids))
            })
            .await?;
        let pid = session.project_id.clone();
        let project = shared
            .db
            .rpc(move |s| async move { s.project(pid).await })
            .await?
            .ok_or_else(|| ErrorObject::internal("the session's project is missing"))?;
        let (generation, tx, rx) = shared.hub.new_channel(shared.config.limits.actor_queue);
        let notes = shared.memory.get(sid);
        let requests: BTreeMap<RequestId, OpenRequest> = open
            .into_iter()
            .map(|r| {
                let driver_id = ids.requests.get(&r.id).cloned();
                (
                    r.id.clone(),
                    OpenRequest {
                        access: None,
                        request: r,
                        driver_id,
                    },
                )
            })
            .collect();
        let request_ids = requests
            .iter()
            .filter_map(|(k, r)| r.driver_id.clone().map(|d| (d, k.clone())))
            .collect();
        let error = session.error.clone();
        // A turn left running without a live actor (the actor died): failed
        // the way a restart would, once this actor runs.
        let orphan = turns
            .iter()
            .rev()
            .find(|t| t.status == ac_protocol::model::TurnStatus::Running)
            .cloned();
        let actor = Actor {
            agent: shared.agents.get(&session.agent_id),
            shared: shared.clone(),
            sid: sid.clone(),
            generation,
            rx,
            last_turn: turns
                .iter()
                .rev()
                .find(|t| !t.is_rewound())
                .map(|t| t.id.clone()),
            session,
            project,
            notes,
            driver_turns: ids.turns.into_iter().collect(),
            driver: None,
            turn: None,
            next_index,
            items: HashMap::new(),
            item_ids: HashMap::new(),
            requests,
            request_ids,
            held: Vec::new(),
            subscribers: HashMap::new(),
            restart_pending: false,
            error,
            stop: false,
            shutdown: Vec::new(),
            orphan,
            deferred: None,
            naming: naming::Naming::default(),
        };
        Ok((actor, tx))
    }

    /// A new actor for a session whose driver is already open (create,
    /// fork), on the agent it was opened with.
    pub(crate) fn with_driver(
        shared: &Arc<Shared>,
        session: Session,
        project: Project,
        (agent, link): (Arc<AgentEntry>, DriverLink),
        next_index: u32,
        last_turn: Option<TurnId>,
        driver_turns: HashMap<TurnId, String>,
    ) -> (Actor, mpsc::Sender<Command>) {
        let (generation, tx, rx) = shared.hub.new_channel(shared.config.limits.actor_queue);
        let actor = Actor {
            agent: Some(agent),
            shared: shared.clone(),
            sid: session.id.clone(),
            generation,
            rx,
            notes: shared.memory.get(&session.id),
            session,
            project,
            driver_turns,
            driver: Some(link),
            turn: None,
            last_turn,
            next_index,
            items: HashMap::new(),
            item_ids: HashMap::new(),
            requests: BTreeMap::new(),
            request_ids: HashMap::new(),
            held: Vec::new(),
            subscribers: HashMap::new(),
            restart_pending: false,
            error: None,
            stop: false,
            shutdown: Vec::new(),
            orphan: None,
            deferred: None,
            naming: naming::Naming::default(),
        };
        (actor, tx)
    }

    /// True when the actor may stop: nothing running, nothing open, nobody
    /// watching, and its driver (if open) can be resumed later.
    fn idle(&self) -> bool {
        self.turn.is_none()
            && self.requests.is_empty()
            && self.items.is_empty()
            && self.subscribers.is_empty()
            && self
                .driver
                .as_ref()
                .is_none_or(|_| self.session.capabilities.resume)
    }

    /// The actor's main loop.
    pub(crate) async fn run(mut self) {
        if let Some(t) = self.orphan.take() {
            self.repair_orphan_turn(t).await;
        }
        // What a change between turns is compared with, from creation (or
        // the first load after a restart).
        self.settle_config_baseline().await;
        loop {
            let idle = self.idle();
            let idle_timeout = self.shared.config.limits.idle_timeout;
            tokio::select! {
                cmd = self.rx.recv() => match cmd {
                    Some(c) => crate::probes::profile_future!(crate::profile::ACTOR_COMMAND, self.handle(c)),
                    None => break,
                },
                ev = next_event(&mut self.driver) => match ev {
                    Some(e) => crate::probes::profile_future!(crate::profile::DRIVER_EVENT, self.on_driver_event(e)),
                    None => self.on_driver_gone().await,
                },
                () = tokio::time::sleep(idle_timeout), if idle => {
                    if self.shared.hub.remove_if_idle(&self.sid, self.generation, &self.rx) {
                        break;
                    }
                }
            }
            if self.stop {
                self.shared.hub.remove(&self.sid, self.generation);
                // Answer whatever was queued before the removal.
                while let Ok(cmd) = self.rx.try_recv() {
                    self.refuse(cmd);
                }
                break;
            }
        }
        if let Some(link) = self.driver.take() {
            link.close(self.timeout()).await;
        }
        // A turn still running when the actor stops (server shutdown) ends
        // here as interrupted, so the store is left consistent.
        // Resumable requests stay open: the driver can answer them after it
        // resumes.
        if self.turn.is_some() {
            self.finish_turn(
                ac_protocol::model::StopReason::Interrupted,
                None,
                Some("the server stopped during this turn".to_owned()),
                true,
            )
            .await;
        }
        for reply in self.shutdown.drain(..) {
            let _ = reply.send(());
        }
    }

    async fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::Subscribe {
                sub,
                rpc_id,
                params,
            } => self.subscribe(sub, rpc_id, params).await,
            Command::Unsubscribe { conn } => {
                self.subscribers.remove(&conn);
            }
            Command::GetSession { reply } => {
                let _ = reply.send(Ok(self.session.clone()));
            }
            Command::WorkflowArchive { seq, reply } => {
                let _ = reply.send(self.workflow_archive(seq).await);
            }
            Command::AutoArchive { cutoff, reply } => {
                let _ = reply.send(self.auto_archive(cutoff).await);
            }
            Command::GetItem { item_id, reply } => {
                let r = self.get_item(item_id).await;
                let _ = reply.send(r);
            }
            Command::Shutdown { reply } => {
                self.stop = true;
                self.shutdown.push(reply);
            }
            cmd => {
                self.hold_events();
                self.handle_answered(cmd).await;
                // Every arm answers; this only covers a future one that
                // does not.
                self.release_events();
            }
        }
    }

    /// Runs a command that carries a [`Responder`] and answers it, while
    /// the events it causes are held.
    async fn handle_answered(&mut self, cmd: Command) {
        match cmd {
            Command::StartTurn { input, reply } => {
                let r = self.start_turn(input).await;
                self.answer(reply, r);
            }
            Command::Steer { input, reply } => {
                let r = self.steer(input).await;
                self.answer(reply, r);
            }
            Command::Interrupt { reply } => {
                let r = self.interrupt().await;
                self.answer(reply, r);
            }
            Command::Respond {
                request_id,
                resolution,
                by,
                reply,
            } => {
                let r = self.respond(request_id, resolution, by).await;
                self.answer(reply, r);
            }
            Command::SetConfig { key, value, reply } => {
                let r = self.set_config(key, value).await;
                self.answer(reply, r);
            }
            Command::Update {
                title,
                archived,
                reply,
            } => {
                let r = self.update(title, archived).await;
                self.answer(reply, r);
            }
            Command::Move { from, to, reply } => {
                let r = self.move_session(from, to).await;
                self.answer(reply, r);
            }
            Command::Delete { reply } => {
                let r = self
                    .delete()
                    .await
                    .map(|()| ac_protocol::methods::SessionDeleteResult {});
                self.answer(reply, r);
            }
            Command::Fork { params, reply } => {
                let r = self.fork(params).await;
                self.answer(reply, r);
            }
            Command::Revert { params, reply } => {
                let r = self.revert(params).await;
                self.answer(reply, r);
            }
            Command::Push { message, reply } => {
                let r = self.push_work(message, push::PushSource::Manual).await;
                self.answer(reply, r);
            }
            Command::FinishWorkflow {
                seq,
                message,
                reply,
            } => {
                let r = self.finish_workflow(seq, message).await;
                self.answer(reply, r);
            }
            Command::PullRequest { params, reply } => {
                let r = self.pull_request(params).await;
                self.answer(reply, r);
            }
            other => self.refuse(other),
        }
    }
}

async fn next_event(link: &mut Option<DriverLink>) -> Option<ac_driver_api::protocol::DriverEvent> {
    match link {
        Some(l) => l.next_event().await,
        None => std::future::pending().await,
    }
}
