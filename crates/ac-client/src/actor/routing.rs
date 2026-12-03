//! Routing session events: cursor tracking, gaps, `sync.lost`, and the
//! result of `session/subscribe`.

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::sync::SessionSubscribeResult;
use ac_protocol::{ErrorObject, SessionId};
use serde_json::Value;

use super::state::{Phase, State, Sub};
use crate::error::CallError;
use crate::subscription::SessionUpdate;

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

    fn seq(&self) -> Option<u64> {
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
    /// The cursor has a gap or the server said `sync.lost`: subscribe again
    /// with the last `seq` delivered.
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
    let _ = sub.tx.send(update);
    if lost {
        Route::Resubscribe
    } else {
        Route::Done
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
        let held = match &mut sub.phase {
            Phase::Subscribing { call, held } if *call == call_id => std::mem::take(held),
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
            other => other,
        };
        match result {
            Ok(result) => {
                sub.last_seq = result.last_seq();
                sub.phase = Phase::Live;
                let _ = sub.tx.send(SessionUpdate::Synced(result));
                if let Some(first) = sub.first.take() {
                    let _ = first.send(Ok(()));
                }
                let mut resubscribe = false;
                for incoming in held {
                    // Events sent before the response are covered by it:
                    // only durable events past its `last_seq` still apply.
                    if incoming.seq().is_none() {
                        continue;
                    }
                    if route_live(sub, incoming) == Route::Resubscribe {
                        resubscribe = true;
                        break;
                    }
                }
                if resubscribe {
                    self.subscribe_session(session_id);
                }
            }
            Err(e) => {
                if let Some(sub) = self.sessions.remove(session_id) {
                    match sub.first {
                        Some(first) => {
                            let _ = first.send(Err(e));
                        }
                        None => {
                            let _ = sub.tx.send(SessionUpdate::Ended(e));
                        }
                    }
                }
            }
        }
    }
}
