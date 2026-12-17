//! Store maintenance on a timer: archive old sessions, prune old events, idempotency records,
//! expired tokens and pairing codes, and close connections whose token has
//! expired or was revoked.
//!
//! The task holds only a weak reference to the server, so it ends when the
//! server is dropped (it is also aborted then).

use std::sync::{Arc, Weak};
use std::time::Duration;

use ac_protocol::events::{EventPayload, SessionChangedData};
use ac_protocol::methods::SessionListParams;
use ac_protocol::model::{SessionPatch, SessionStatus, SessionSummary, Workspace};
use ac_protocol::{SessionId, Timestamp};
use ac_store::{EventRetention, SessionBatch};
use tokio::task::JoinHandle;

use crate::actor::Command;
use crate::hub;
use crate::server::Shared;

/// Starts the timer. The first round runs one interval after start.
pub(crate) fn spawn(shared: &Arc<Shared>) -> JoinHandle<()> {
    let weak: Weak<Shared> = Arc::downgrade(shared);
    let every = shared.config.limits.maintenance_interval;
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(every).await;
            let Some(shared) = weak.upgrade() else { break };
            run_once(&shared).await;
        }
    })
}

fn before(now: Timestamp, d: Duration) -> Timestamp {
    let ms = i64::try_from(d.as_millis()).unwrap_or(i64::MAX);
    Timestamp::from_unix_millis(now.unix_millis().saturating_sub(ms))
        .or_else(|| Timestamp::from_unix_millis(0))
        .unwrap_or(now)
}

pub(crate) fn archive_cutoff(now: Timestamp) -> Timestamp {
    before(now, Duration::from_secs(14 * 24 * 60 * 60))
}

pub(crate) fn stale(s: &SessionSummary, cutoff: Timestamp) -> bool {
    !s.archived
        && !matches!(s.workspace, Workspace::Worktree(_))
        && s.updated_at < cutoff
        && matches!(
            s.status,
            SessionStatus::Idle | SessionStatus::Closed | SessionStatus::Error
        )
}

/// Neither age nor a successful turn establishes that Git work has landed.
/// Keep the old inactivity rule for chats outside Git repositories.
pub(crate) async fn outside_git(shared: &Shared, session: &SessionSummary) -> bool {
    if crate::questions::is_questions(&session.project_id) {
        return true;
    }
    let Workspace::InPlace(w) = &session.workspace else {
        return false;
    };
    let id = session.project_id.clone();
    let Ok(Some(project)) = shared
        .db
        .run(move |s| async move { s.project(id).await })
        .await
    else {
        return false;
    };
    if project.git {
        return false;
    }
    // A directory can become a repository after being added.
    let workspace = &shared.services.workspace;
    workspace.git().is_none()
        || workspace
            .inspect_project(&w.path)
            .await
            .is_ok_and(|p| !p.git)
}

pub(crate) fn archive_batch(sid: &SessionId, now: Timestamp) -> SessionBatch {
    let mut batch = SessionBatch::new(sid.clone());
    let patch = SessionPatch {
        archived: Some(true),
        updated_at: Some(now),
        ..SessionPatch::default()
    };
    batch.patch_session(patch.clone());
    batch.append_event_at(now, EventPayload::SessionUpdated(patch));
    batch
}

/// Start-up repair has exclusive access until it releases this session.
/// Avoid loading a live actor and its history for every old conversation.
pub(crate) async fn archive_at_start(shared: &Shared, sid: &SessionId) {
    let batch = archive_batch(sid, shared.now());
    match shared
        .db
        .run(move |s| async move { s.commit(batch).await })
        .await
    {
        Ok(c) => {
            for event in &c.events {
                shared.feed.hooks.dispatch(event, Some(&c.session));
            }
            shared
                .feed
                .publish(EventPayload::SessionChanged(SessionChangedData {
                    session: SessionSummary::from(&c.session),
                }));
        }
        Err(e) => tracing::warn!(session = %sid, error = %e, "archiving session failed"),
    }
}

/// Once running, the actor must recheck eligibility in order with user commands.
async fn archive_old(shared: &Arc<Shared>, cutoff: Timestamp) -> Result<(), ac_store::Error> {
    let mut cursor = None;
    loop {
        let params = SessionListParams {
            cursor,
            limit: Some(500),
            ..SessionListParams::default()
        };
        let page = shared
            .db
            .run(move |s| async move { s.list_sessions(params).await })
            .await?;
        for s in page.items.iter().filter(|s| stale(s, cutoff)) {
            if !outside_git(shared, s).await {
                continue;
            }
            if let Err(e) = hub::call(shared, &s.id, |reply| Command::AutoArchive {
                cutoff,
                reply,
            })
            .await
            {
                tracing::warn!(session = %s.id, error = %e, "archiving session failed");
            }
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            return Ok(());
        }
    }
}

/// One round of maintenance. Failures are logged; the next round tries
/// again.
pub(crate) async fn run_once(shared: &Arc<Shared>) {
    let limits = &shared.config.limits;
    let now = shared.now();
    let retention = EventRetention {
        before: before(now, limits.event_retention),
        keep_latest: limits.event_keep_latest,
    };
    let keep = limits.idempotency_retention;
    let pruned = shared
        .db
        .run(move |s| async move {
            let events = s.prune_events(retention).await?;
            let keys = s.prune_idempotency(now, keep).await?;
            let tokens = s.prune_expired_tokens(now).await?;
            let codes = s.prune_pairing_codes(now).await?;
            let valid: Vec<_> = s.tokens().await?.into_iter().map(|t| t.id).collect();
            Ok((events, keys, tokens, codes, valid))
        })
        .await;
    match pruned {
        Ok((events, keys, tokens, codes, valid)) => {
            let closed = close_invalid(shared, now, &valid).await;
            tracing::debug!(
                events,
                keys,
                tokens,
                codes,
                closed,
                "store maintenance done"
            );
        }
        Err(e) => tracing::warn!(error = %e, "store maintenance failed"),
    }
    if let Err(e) = archive_old(shared, archive_cutoff(now)).await {
        tracing::warn!(error = %e, "listing sessions for archiving failed");
    }
    if let Err(e) = crate::workflows::merge::check(shared).await {
        tracing::warn!(error = %e.message, "checking for merged sessions failed");
    }
}

/// Closes connections whose token expired or was revoked. A connection
/// found with a token missing from `valid` is checked again against a list
/// read afterwards: its token may have been created (by pairing, say) after
/// `valid` was read.
async fn close_invalid(
    shared: &Arc<Shared>,
    now: Timestamp,
    valid: &[ac_protocol::TokenId],
) -> usize {
    let suspects = shared.conns.invalid(now, valid);
    if suspects.is_empty() {
        return 0;
    }
    match shared.db.run(|s| async move { s.tokens().await }).await {
        Ok(fresh) => {
            let fresh: Vec<_> = fresh.into_iter().map(|t| t.id).collect();
            shared.conns.close_invalid(&suspects, now, &fresh)
        }
        Err(e) => {
            tracing::warn!(error = %e, "reading tokens failed; no connection closed");
            0
        }
    }
}
