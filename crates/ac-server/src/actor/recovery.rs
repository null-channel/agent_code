//! Repair of sessions that were in the middle of a turn when the process
//! (or an actor) died.
//!
//! At start-up, every session stored as `running` or `waiting` is fixed in
//! one batch: items still in progress become `cancelled`, open requests
//! `expired` (the driver ids needed to answer them died with the process),
//! running turns `failed` with a usage row, and the session `idle`. Each
//! change gets its durable event, so a client replaying from an old cursor
//! sees the same story.

use std::sync::Arc;

use ac_protocol::events::{
    EventPayload, ItemCompletedData, RequestResolvedData, TurnCompletedData,
};
use ac_protocol::methods::{SessionListParams, UsagePurpose, UsageRow};
use ac_protocol::model::{
    Item, ItemStatus, Request, RequestStatus, Session, SessionPatch, SessionStatus, StopReason,
    Turn, TurnStatus,
};
use ac_protocol::{DriverKind, SessionId, Timestamp};
use ac_store::{SessionBatch, UsageTotals};

use super::Actor;
use crate::error::ServerError;
use crate::fit::{self, FitLimits};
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

/// The batch that closes everything left open.
fn repair_batch(
    shared: &Shared,
    session: &Session,
    running: Vec<Turn>,
    items: Vec<Item>,
    requests: Vec<Request>,
) -> SessionBatch {
    let now = Timestamp::now();
    let limits = fit_limits(shared);
    let mut batch = SessionBatch::new(session.id.clone());
    for mut item in items {
        item.status = ItemStatus::Cancelled;
        item.completed_at = Some(now);
        fit::fit_body(&mut item.body, limits);
        batch.put_item(item.clone());
        batch.append_event(EventPayload::ItemCompleted(ItemCompletedData {
            item: fit::for_wire(&item, limits),
        }));
    }
    for mut r in requests {
        r.status = RequestStatus::Expired;
        r.resolved_at = Some(now);
        batch.put_request(r.clone());
        batch.append_event(EventPayload::RequestResolved(RequestResolvedData {
            request: r,
        }));
    }
    let mut totals = UsageTotals::new();
    if let Some(epoch) = Timestamp::from_unix_millis(0) {
        totals.add(&session.usage, epoch);
    }
    for mut t in running {
        t.status = TurnStatus::Failed;
        t.stop_reason = Some(StopReason::Error);
        t.completed_at = Some(now);
        t.error = Some(STOPPED.to_owned());
        batch.put_turn(t.clone());
        batch.append_event(EventPayload::TurnCompleted(TurnCompletedData {
            turn: t.clone(),
        }));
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
    let patch = SessionPatch {
        status: (session.status != SessionStatus::Idle).then_some(SessionStatus::Idle),
        usage: Some(totals.total()),
        updated_at: Some(now),
        ..SessionPatch::default()
    };
    batch.patch_session(patch.clone());
    batch.append_event(EventPayload::SessionUpdated(patch));
    batch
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
            let open = s.open_requests(id).await?;
            Ok(Some((session, turns, items, open)))
        })
        .await?;
    let Some((session, turns, items, open)) = loaded else {
        return Ok(());
    };
    let running: Vec<Turn> = turns
        .into_iter()
        .filter(|t| t.status == TurnStatus::Running)
        .collect();
    let batch = repair_batch(shared, &session, running, items, open);
    shared
        .db
        .run(move |s| async move { s.commit(batch).await })
        .await?;
    tracing::info!(session = %sid, "repaired a session interrupted by a restart");
    Ok(())
}

/// Repairs every session left `running` or `waiting`.
pub(crate) async fn repair(shared: &Arc<Shared>) -> Result<(), ServerError> {
    let mut ids = Vec::new();
    let mut cursor = None;
    loop {
        let params = SessionListParams {
            cursor: cursor.take(),
            limit: Some(500),
            project_id: None,
            status: Some(vec![SessionStatus::Running, SessionStatus::Waiting]),
            include_archived: true,
        };
        let page = shared
            .db
            .run(move |s| async move { s.list_sessions(params).await })
            .await?;
        ids.extend(page.items.into_iter().map(|s| s.id));
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => break,
        }
    }
    for sid in ids {
        repair_session(shared, sid).await?;
    }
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
        let requests: Vec<Request> = std::mem::take(&mut self.requests)
            .into_values()
            .map(|r| r.request)
            .collect();
        let batch = repair_batch(&self.shared, &self.session, vec![turn], items, requests);
        self.commit_logged(batch).await;
    }
}
