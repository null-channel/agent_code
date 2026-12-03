//! Store maintenance on a timer: prune old events, idempotency records,
//! expired tokens and pairing codes, and close connections whose token has
//! expired or was revoked.
//!
//! The task holds only a weak reference to the server, so it ends when the
//! server is dropped (it is also aborted then).

use std::sync::{Arc, Weak};

use ac_protocol::Timestamp;
use ac_store::EventRetention;
use tokio::task::JoinHandle;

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

fn before(now: Timestamp, d: std::time::Duration) -> Timestamp {
    let ms = i64::try_from(d.as_millis()).unwrap_or(i64::MAX);
    Timestamp::from_unix_millis(now.unix_millis().saturating_sub(ms))
        .or_else(|| Timestamp::from_unix_millis(0))
        .unwrap_or(now)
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
            let closed = shared.conns.close_invalid(now, &valid);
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
}
