//! Repair of sessions that were in the middle of a turn when the process
//! (or an actor) died.
//!
//! At start-up, every session stored as `running` or `waiting` is fixed in
//! one batch: items still in progress become `cancelled`, open requests
//! `expired` unless they are `resumable` and their driver id is stored (the
//! driver can still answer those after it resumes), running turns `failed`
//! with a usage row, and the session `idle` (or `waiting` while a resumable
//! request stays open). A session stored as `idle` or `error` can still hold
//! items in progress (the process died just after its turn ended, while
//! the driver was still sending items); those are cancelled too, and its
//! status is kept. Each change gets its durable event, so a client
//! replaying from an old cursor sees the same story; a session with
//! nothing to fix (one kept `waiting` on a resumable request, say) gets no
//! batch and no event, however often the server restarts.
//!
//! Repair may run in the background while connections are served; it
//! reports its progress to [`crate::server::repair::RepairGate`], which
//! holds back anything that would load a session it may still change, and
//! announces each repaired session's new status on the server feed.

use std::sync::Arc;

use ac_protocol::events::{
    EventPayload, ItemCompletedData, ItemStartedData, RequestResolvedData, SessionChangedData,
    TurnCompletedData,
};
use ac_protocol::methods::{SessionListParams, UsagePurpose, UsageRow};
use ac_protocol::model::{
    Item, ItemBody, ItemStatus, Liveness, NoticeItem, Request, RequestStatus, Session,
    SessionPatch, SessionStatus, SessionSummary, StopReason, Turn, TurnStatus,
};
use ac_protocol::{DriverKind, ItemId, SessionId, Timestamp};
use ac_store::{SessionBatch, UsageTotals};

use super::Actor;
use super::watch::suspend_after_lost_turn;
use crate::error::ServerError;
use crate::fit::{self, FitLimits};
use crate::maintenance;
use crate::server::Shared;

const STOPPED: &str = "the server stopped during this turn";

fn fit_limits(shared: &Shared) -> FitLimits {
    FitLimits {
        tool: shared.config.limits.tool_content_bytes,
        text: shared.config.limits.item_text_bytes,
    }
}

fn driver_kind(shared: &Shared, session: &Session) -> DriverKind {
    shared
        .agents
        .get(&session.agent_id)
        .map_or_else(|| DriverKind::from("unknown"), |a| a.def.driver.clone())
}

/// The status a repaired session ends with: `waiting` while a resumable
/// request stays open; otherwise `idle` for a session that was in a turn,
/// and the stored status (`idle` or `error`) for one that was not.
fn repaired_status(session: &Session, still_waiting: bool) -> SessionStatus {
    if still_waiting {
        SessionStatus::Waiting
    } else if matches!(
        session.status,
        SessionStatus::Running | SessionStatus::Waiting
    ) {
        SessionStatus::Idle
    } else {
        session.status.clone()
    }
}

/// The batch that closes everything left open, or `None` when nothing is.
fn repair_batch(
    shared: &Shared,
    session: &Session,
    running: Vec<Turn>,
    items: Vec<Item>,
    requests: Vec<Request>,
    still_waiting: bool,
    notice: Option<NoticeItem>,
) -> Option<SessionBatch> {
    let status = repaired_status(session, still_waiting);
    if running.is_empty() && items.is_empty() && requests.is_empty() && status == session.status {
        return None;
    }
    let failed_turns = !running.is_empty();
    let now = shared.now();
    let limits = fit_limits(shared);
    let mut batch = SessionBatch::new(session.id.clone());
    for mut item in items {
        item.status = ItemStatus::Cancelled;
        item.completed_at = Some(now);
        fit::fit_body(&mut item.body, limits);
        batch.put_item(item.clone());
        batch.append_event_at(
            now,
            EventPayload::ItemCompleted(ItemCompletedData {
                item: fit::for_wire(&item, limits),
            }),
        );
    }
    for mut r in requests {
        r.status = RequestStatus::Expired;
        r.resolved_at = Some(now);
        batch.put_request(r.clone());
        batch.append_event_at(
            now,
            EventPayload::RequestResolved(RequestResolvedData { request: r }),
        );
    }
    let mut totals = UsageTotals::new();
    if let Some(epoch) = Timestamp::from_unix_millis(0) {
        totals.add(&session.usage, epoch);
    }
    // Said in the first running turn (see `watch::suspend_after_lost_turn`).
    if let (Some(notice), Some(t)) = (notice, running.first()) {
        let item = Item {
            id: ItemId::generate(),
            turn_id: t.id.clone(),
            parent_id: None,
            status: ItemStatus::Completed,
            created_at: now,
            completed_at: Some(now),
            body: ItemBody::Notice(notice),
        };
        batch.put_item(item.clone());
        let wire = fit::for_wire(&item, limits);
        batch.append_event_at(
            now,
            EventPayload::ItemStarted(ItemStartedData { item: wire.clone() }),
        );
        batch.append_event_at(
            now,
            EventPayload::ItemCompleted(ItemCompletedData { item: wire }),
        );
    }
    for mut t in running {
        t.status = TurnStatus::Failed;
        t.stop_reason = Some(StopReason::Error);
        t.completed_at = Some(now);
        t.error = Some(STOPPED.to_owned());
        batch.put_turn(t.clone());
        batch.append_event_at(
            now,
            EventPayload::TurnCompleted(TurnCompletedData { turn: t.clone() }),
        );
        batch.insert_usage(UsageRow {
            turn_id: Some(t.id.clone()),
            session_id: session.id.clone(),
            project_id: session.project_id.clone(),
            agent_id: session.agent_id.clone(),
            driver: driver_kind(shared, session),
            model: t.model.clone().or(session.config.model.clone()),
            purpose: UsagePurpose::Turn,
            started_at: t.started_at,
            usage: t.usage.clone(),
        });
        totals.add(&t.usage, t.started_at);
    }
    let status_changed = session.status != status;
    if status_changed || failed_turns {
        let patch = SessionPatch {
            status: status_changed.then_some(status),
            usage: failed_turns.then(|| totals.total()),
            updated_at: Some(now),
            ..SessionPatch::default()
        };
        batch.patch_session(patch.clone());
        batch.append_event_at(now, EventPayload::SessionUpdated(patch));
    }
    Some(batch)
}

/// Repairs one session from what the store holds.
async fn repair_session(shared: &Arc<Shared>, sid: SessionId) -> Result<(), ac_store::Error> {
    let id = sid.clone();
    let loaded = shared
        .db
        .run(move |s| async move {
            let Some(session) = s.session(id.clone()).await? else {
                return Ok(None);
            };
            let turns = s.session_turns(id.clone()).await?;
            let items = s.in_progress_items(id.clone()).await?;
            let open = s.open_requests(id.clone()).await?;
            let ids = s.driver_ids(id).await?;
            Ok(Some((session, turns, items, open, ids)))
        })
        .await?;
    let Some((session, turns, items, open, ids)) = loaded else {
        return Ok(());
    };
    let running: Vec<Turn> = turns
        .into_iter()
        .filter(|t| t.status == TurnStatus::Running)
        .collect();
    let (keep, expire) = split_requests(open, |r| ids.requests.contains_key(&r.id));
    let notice = if running.is_empty() {
        None
    } else {
        suspend_after_lost_turn(shared, &session.project_id, &session.id).await
    };
    let Some(batch) = repair_batch(
        shared,
        &session,
        running,
        items,
        expire,
        !keep.is_empty(),
        notice,
    ) else {
        return Ok(());
    };
    let before = session.status.clone();
    let committed = shared
        .db
        .run(move |s| async move { s.commit(batch).await })
        .await?;
    for event in &committed.events {
        shared.feed.hooks.dispatch(event, Some(&committed.session));
    }
    if committed.session.status != before {
        // Clients may already be watching (repair runs in the background).
        shared
            .feed
            .publish(EventPayload::SessionChanged(SessionChangedData {
                session: SessionSummary::from(&committed.session),
            }));
    }
    tracing::info!(session = %sid, "repaired a session interrupted by a restart");
    Ok(())
}

/// Splits open requests into those that survive a restart (resumable, with
/// a known driver id) and those that expire.
fn split_requests(
    open: Vec<Request>,
    has_driver_id: impl Fn(&Request) -> bool,
) -> (Vec<Request>, Vec<Request>) {
    open.into_iter()
        .partition(|r| r.liveness == Liveness::Resumable && has_driver_id(r))
}

/// Repairs every session left `running` or `waiting`, and every other
/// session that still holds items in progress. Use the same scan to archive
/// inactive sessions that need no repair.
pub(crate) async fn repair(
    shared: &Arc<Shared>,
    archive_before: Option<Timestamp>,
) -> Result<(), ServerError> {
    let mut sessions = Vec::new();
    let mut cursor = None;
    loop {
        // CONTRACT: a store query for the sessions holding items in
        // progress would avoid looking at every session here.
        let params = SessionListParams {
            cursor: cursor.take(),
            limit: Some(500),
            project_id: None,
            status: None,
            include_archived: true,
        };
        let page = shared
            .db
            .run(move |s| async move { s.list_sessions(params).await })
            .await?;
        sessions.extend(page.items.into_iter().map(|s| {
            let archive = archive_before.is_some_and(|cutoff| maintenance::stale(&s, cutoff));
            (s, archive)
        }));
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => break,
        }
    }
    // Sessions in a turn first: their projects' configuration waits for
    // them (see `RepairGate::wait_project`).
    let in_turn =
        |st: &SessionStatus| matches!(st, SessionStatus::Running | SessionStatus::Waiting);
    sessions.sort_by_key(|(s, _)| !in_turn(&s.status));
    shared.repair.listed(
        sessions.iter().map(|(s, _)| s.id.clone()),
        sessions
            .iter()
            .filter(|(s, _)| in_turn(&s.status) && !shared.hub.is_live(&s.id))
            .map(|(s, _)| (s.id.clone(), s.project_id.clone())),
    );
    for (session, archive) in sessions {
        let r = check_session(shared, &session, archive).await;
        shared.repair.checked(&session.id);
        r?;
    }
    Ok(())
}

/// Repairs one listed session if it needs it.
async fn check_session(
    shared: &Arc<Shared>,
    session: &SessionSummary,
    archive: bool,
) -> Result<(), ServerError> {
    let sid = &session.id;
    if shared.hub.is_live(sid) {
        // A session this process made: its actor owns it, and nothing of
        // it was left over from the last stop.
        return Ok(());
    }
    let in_turn = matches!(
        session.status,
        SessionStatus::Running | SessionStatus::Waiting
    );
    if !in_turn {
        let id = sid.clone();
        let items = shared
            .db
            .run(move |s| async move { s.in_progress_items(id).await })
            .await?;
        if items.is_empty() {
            if archive && maintenance::outside_git(shared, session).await {
                maintenance::archive_at_start(shared, sid).await;
            }
            return Ok(());
        }
    }
    repair_session(shared, sid.clone()).await?;
    Ok(())
}

impl Actor {
    /// Fails a turn found running when the actor loaded (its previous actor
    /// died without ending it).
    pub(super) async fn repair_orphan_turn(&mut self, turn: Turn) {
        let sid = self.sid.clone();
        let items = match self
            .shared
            .db
            .run(move |s| async move { s.in_progress_items(sid).await })
            .await
        {
            Ok(i) => i,
            Err(e) => {
                tracing::error!(error = %e, "loading items to repair failed");
                return;
            }
        };
        let all = std::mem::take(&mut self.requests);
        let (keep, expire): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|(_, r)| r.request.liveness == Liveness::Resumable && r.driver_id.is_some());
        let requests: Vec<Request> = expire.into_iter().map(|(_, r)| r.request).collect();
        self.requests = keep.into_iter().collect();
        self.request_ids
            .retain(|_, rid| self.requests.contains_key(rid));
        let waiting = !self.requests.is_empty();
        let notice =
            suspend_after_lost_turn(&self.shared, &self.session.project_id, &self.sid).await;
        if notice.is_some() {
            self.project.trusted = false;
        }
        if let Some(batch) = repair_batch(
            &self.shared,
            &self.session,
            vec![turn],
            items,
            requests,
            waiting,
            notice,
        ) {
            self.commit_logged(batch).await;
        }
    }
}
