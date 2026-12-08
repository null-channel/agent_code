//! Routing session events: cursor tracking, gaps, `sync.lost`, and the
//! result of `session/subscribe`, including retries of a failed one.

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::sync::{SessionReplay, SessionSubscribeResult};
use ac_protocol::{ErrorObject, SessionId};
use serde_json::Value;
use tokio::time::Instant;

use super::state::State;
use super::sub::{Delivered, Phase, Sub, is_permanent};
use crate::error::CallError;
use crate::subscription::{Resync, SessionUpdate};

/// An `event` notification, parsed or not.
pub(crate) enum Incoming {
    Parsed(Box<Event>),
    /// Unparseable, but its envelope fields were read where possible so the
    /// cursor can still advance.
    Malformed {
        session_id: Option<SessionId>,
        seq: Option<u64>,
        error: String,
    },
}

impl Incoming {
    pub(crate) fn parse(params: Option<Value>) -> Self {
        let value = params.unwrap_or(Value::Null);
        match serde_json::from_value::<Event>(value.clone()) {
            Ok(ev) => Self::Parsed(Box::new(ev)),
            Err(e) => Self::Malformed {
                session_id: value
                    .get("session_id")
                    .and_then(Value::as_str)
                    .and_then(|s| SessionId::parse(s).ok()),
                seq: value.get("seq").and_then(Value::as_u64),
                error: e.to_string(),
            },
        }
    }

    pub(crate) fn session_id(&self) -> Option<&SessionId> {
        match self {
            Self::Parsed(ev) => ev.session_id.as_ref(),
            Self::Malformed { session_id, .. } => session_id.as_ref(),
        }
    }

    pub(crate) fn seq(&self) -> Option<u64> {
        match self {
            Self::Parsed(ev) => ev.seq,
            Self::Malformed { seq, .. } => *seq,
        }
    }

    fn into_update(self) -> (SessionUpdate, bool) {
        match self {
            Self::Parsed(ev) => {
                let lost = matches!(ev.payload, EventPayload::SyncLost(_));
                (SessionUpdate::Event(ev), lost)
            }
            Self::Malformed { seq, error, .. } => (SessionUpdate::Skipped { seq, error }, false),
        }
    }
}

/// What routing an event asks of the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Done,
    /// The cursor has a gap, the server said `sync.lost`, or the consumer
    /// fell behind: subscribe again with the cursor now held.
    Resubscribe,
}

/// Delivers an event to a live subscription, dropping repeats and turning a
/// gap into a resubscribe.
pub(crate) fn route_live(sub: &mut Sub, incoming: Incoming) -> Route {
    if let Some(seq) = incoming.seq() {
        match sub.last_seq {
            Some(last) if seq <= last => return Route::Done,
            Some(last) if seq > last + 1 => {
                tracing::debug!(last, seq, "gap in session events; resubscribing");
                return Route::Resubscribe;
            }
            _ => sub.last_seq = Some(seq),
        }
    }
    let (update, lost) = incoming.into_update();
    if sub.deliver(update) == Delivered::Lagged || lost {
        Route::Resubscribe
    } else {
        Route::Done
    }
}

/// True when the durable events of a replay asked for after `after` skip a
/// `seq`: applying it would leave a hole, so only a snapshot can repair it.
pub(crate) fn replay_has_gap(after: Option<u64>, replay: &SessionReplay) -> bool {
    let Some(mut cursor) = after else {
        return false;
    };
    for seq in replay.events.iter().filter_map(|e| e.seq) {
        if seq <= cursor {
            continue;
        }
        if seq > cursor + 1 {
            return true;
        }
        cursor = seq;
    }
    false
}

/// The cursor after a subscribe result. A replay never moves it back.
fn cursor_after(before: Option<u64>, result: &SessionSubscribeResult) -> Option<u64> {
    match result {
        SessionSubscribeResult::Replay(r) => {
            let replayed = r.events.iter().filter_map(|e| e.seq).max();
            [before, replayed, Some(r.last_seq)]
                .into_iter()
                .flatten()
                .max()
        }
        other => other.last_seq(),
    }
}

impl State {
    /// Handles the response to `session/subscribe`.
    pub(super) fn on_session_subscribed(
        &mut self,
        session_id: &SessionId,
        call_id: i64,
        outcome: Result<Value, ErrorObject>,
    ) {
        let Some(sub) = self.sessions.get_mut(session_id) else {
            return;
        };
        let (held, overflowed) = match &mut sub.phase {
            Phase::Subscribing {
                call,
                held,
                overflowed,
            } if *call == call_id => (std::mem::take(held), *overflowed),
            _ => return, // superseded by a later subscribe
        };
        let result = outcome.map_err(CallError::Rpc).and_then(|v| {
            serde_json::from_value::<SessionSubscribeResult>(v)
                .map_err(|e| CallError::Decode(e.to_string()))
        });
        let result = match result {
            Ok(SessionSubscribeResult::Unknown(u)) => {
                if sub.last_seq.is_some() {
                    // protocol.md: a client that meets a mode it does not
                    // know subscribes again without `after_seq`.
                    sub.last_seq = None;
                    self.subscribe_session(session_id);
                    return;
                }
                Err(CallError::Decode(format!(
                    "unknown subscribe mode `{}`",
                    u.tag
                )))
            }
            Ok(SessionSubscribeResult::Replay(r)) if replay_has_gap(sub.last_seq, &r) => {
                // The replay itself skips a `seq`: delivering it would leave
                // a hole. Ask for a snapshot instead.
                tracing::debug!("gap inside a replay; resubscribing for a snapshot");
                sub.last_seq = None;
                self.subscribe_session(session_id);
                return;
            }
            other => other,
        };
        match result {
            Ok(result) => {
                sub.retries = 0;
                sub.last_seq = cursor_after(sub.last_seq, &result);
                sub.phase = Phase::Live;
                if sub.deliver(SessionUpdate::Synced(result)) == Delivered::Lagged {
                    self.subscribe_session(session_id);
                    return;
                }
                if let Some(first) = sub.first.take() {
                    let _ = first.send(Ok(()));
                }
                let mut resubscribe = overflowed;
                for incoming in held {
                    if resubscribe {
                        break;
                    }
                    // Only durable events were held; those up to the
                    // result's `last_seq` are dropped as repeats.
                    resubscribe = route_live(sub, incoming) == Route::Resubscribe;
                }
                if resubscribe {
                    self.subscribe_session(session_id);
                }
            }
            Err(e) => self.on_session_subscribe_failed(session_id, e),
        }
    }

    /// A `session/subscribe` failed. The first one fails the caller. A
    /// resubscribe ends the subscription only for an error that cannot heal
    /// (or once the backoff allows no more attempts); otherwise it is
    /// retried with backoff and the consumer is told it is resynchronising.
    fn on_session_subscribe_failed(&mut self, session_id: &SessionId, e: CallError) {
        let Some(sub) = self.sessions.get_mut(session_id) else {
            return;
        };
        // `unavailable`: the session's computer is not connected. That heals
        // only when the computer is back, which `machine.changed` announces;
        // the attempts are not used up meanwhile and the timer is only a
        // slow fallback (protocol: wait for `machine.changed` instead of
        // retrying on a timer).
        let machine = e.unavailable_machine().map(str::to_owned);
        let allowed = machine.is_some() || self.backoff.allows(sub.retries + 1);
        if sub.first.is_none() && !is_permanent(&e) && allowed {
            let retry_in = if machine.is_some() {
                self.backoff.max
            } else {
                sub.retries += 1;
                self.backoff.delay(sub.retries)
            };
            tracing::debug!(error = %e, ?retry_in, "session/subscribe failed; retrying");
            sub.phase = Phase::Retrying {
                at: Instant::now() + retry_in,
                machine,
            };
            // On overflow the consumer gets the lag marker instead; the
            // retry goes ahead either way.
            let _ = sub.deliver(SessionUpdate::Resyncing(Resync::Retrying {
                error: e,
                retry_in,
            }));
            return;
        }
        if let Some(sub) = self.sessions.remove(session_id) {
            match sub.first {
                Some(first) => {
                    let _ = first.send(Err(e));
                }
                None => sub.tx.push_last(SessionUpdate::Ended(e)),
            }
        }
    }
}
