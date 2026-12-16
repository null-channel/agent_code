//! `session/fork`: a new session with copies of this one's history up to a
//! turn.
//!
//! The driver forks its conversation first; then the fork's workspace is
//! made (a worktree fork starts from the files of the turn it forks at),
//! the history is copied with new ids, and the new session is stored and
//! started like a created one. Last, every checkpoint the copied turns name
//! is shared with the fork, so its diffs, reverts and reads keep working
//! after this session is deleted.

use std::collections::HashMap;
use std::sync::Arc;

use ac_driver_api::protocol::DriverError;
use ac_protocol::methods::{SessionForkParams, SessionForkResult};
use ac_protocol::model::{
    ForkOrigin, Item, Project, Request, RequestStatus, Turn, TurnStatus, Workspace, WorkspaceMode,
    WorkspaceSpec,
};
use ac_protocol::{ErrorObject, ItemId, RequestId, SessionId, Timestamp, TurnId};

use super::Actor;
use super::create::{BatchExtra, NewSession, blank_session, cleanup, launch, session_created};
use super::link::timed;
use crate::error::driver_error;
use crate::server::Shared;
use crate::services::WorkspaceCtx;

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

/// Every checkpoint id the turns name, without repeats, in order.
fn checkpoint_ids(turns: &[Turn]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for t in turns {
        let Some(cp) = &t.checkpoint else { continue };
        for id in [&cp.before, &cp.after].into_iter().flatten() {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
    }
    ids
}

/// The files a fork at `at` starts from: the checkpoint after the turn, or
/// before it when none was taken after.
fn fork_point(at: &Turn) -> Option<String> {
    let cp = at.checkpoint.as_ref()?;
    cp.after.clone().or_else(|| cp.before.clone())
}

impl Actor {
    pub(super) async fn fork(
        &mut self,
        p: SessionForkParams,
    ) -> Result<SessionForkResult, ErrorObject> {
        crate::questions::require_workspace(&self.project.id)?;
        if !self.session.capabilities.fork {
            return Err(ErrorObject::unsupported("fork"));
        }
        if self.turn.is_some() {
            return Err(ErrorObject::conflict("a turn is running"));
        }
        let bound = self.check_trust(false).await?;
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
        // After the driver session is open, so a session reopened after a
        // restart forks onto the agent it now runs on.
        let agent = self
            .agent_for_fork(bound)
            .await?
            .ok_or_else(|| ErrorObject::invalid_state("the session's agent is not configured"))?;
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
        let workspace = fork_workspace(
            self.shared.clone(),
            self.project.clone(),
            self.session.workspace.clone(),
            new_id.clone(),
            p.workspace,
            fork_point(&at),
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
        let shared_ids = checkpoint_ids(&copies.turns);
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
                bind_to: bound.then(|| self.project.id.clone()),
            },
        )
        .await?;
        share_checkpoints(
            self.shared.clone(),
            self.project.clone(),
            self.sid.clone(),
            new_id,
            shared_ids,
        )
        .await;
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

/// The fork's workspace: the one asked for, else the same as the parent's
/// (a new worktree for a worktree session). A new worktree starts from the
/// files at checkpoint `from` when there is one.
async fn fork_workspace(
    shared: Arc<Shared>,
    project: Project,
    parent: Workspace,
    new_id: SessionId,
    spec: Option<WorkspaceSpec>,
    from: Option<String>,
) -> Result<Workspace, ErrorObject> {
    let spec = match (spec, parent) {
        (Some(s), _) => s,
        (None, Workspace::Worktree(_)) => WorkspaceSpec {
            mode: WorkspaceMode::Worktree,
            ..WorkspaceSpec::default()
        },
        (None, w) => return Ok(w),
    };
    match (&spec.mode, from) {
        (WorkspaceMode::Worktree, Some(cp)) => shared
            .services
            .workspace
            .create_worktree_at(&project, &new_id, &spec, &cp)
            .await
            .map_err(|e| e.to_error_object()),
        _ => super::create::make_workspace(&shared, &project, &new_id, Some(spec)).await,
    }
}

/// Gives the fork its own hold on the checkpoints its copied turns name.
/// A checkpoint the parent no longer holds (one copied into it by a fork
/// made before checkpoints were shared, say) is skipped and logged; the
/// rest are shared.
async fn share_checkpoints(
    shared: Arc<Shared>,
    project: Project,
    parent: SessionId,
    fork: SessionId,
    ids: Vec<String>,
) {
    if ids.is_empty() {
        return;
    }
    let ws = shared.services.workspace.clone();
    let ctx = WorkspaceCtx {
        project: project.clone(),
        session_id: Some(fork.clone()),
        path: project.root.clone(),
    };
    if ws.share_checkpoints(&ctx, &parent, &ids).await.is_ok() {
        return;
    }
    for id in ids {
        if let Err(e) = ws
            .share_checkpoints(&ctx, &parent, std::slice::from_ref(&id))
            .await
        {
            tracing::warn!(
                session = %fork,
                checkpoint = %id,
                error = %e,
                "a checkpoint could not be shared with the fork"
            );
        }
    }
}
