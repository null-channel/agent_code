//! A connection's bounded outbound queue (protocol.md section 8,
//! "Backpressure").
//!
//! Everything the server sends a connection goes through one queue:
//! responses, session events and server feed events, in order. When the
//! queue is full:
//!
//! - an `item.delta` is appended to a queued delta for the same item and
//!   channel when that is the newest queued event for the item;
//! - an `item.updated` replaces the newest queued delta or update for the
//!   same item (its body is complete, so nothing is lost);
//! - `usage.updated` and `rate_limit.updated` replace their queued
//!   predecessor for the same turn or limit;
//! - anything else for a session (a durable event, or an ephemeral one that
//!   cannot be merged) makes the session's events "lost": every queued event
//!   of that session is discarded, one `sync.lost` is queued, and later
//!   events for that session are refused until the client resubscribes.
//!
//! Nothing is dropped silently. Responses and server feed events are always
//! queued; a client that stops reading altogether is disconnected when the
//! queue reaches a hard limit.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use ac_protocol::driver::RateLimitInfo;
use ac_protocol::events::{EVENT_METHOD, Event, EventPayload, RateLimitUpdatedData, SyncLostData};
use ac_protocol::framing::MAX_MESSAGE_BYTES;
use ac_protocol::{ErrorObject, ItemId, Message, RpcNotification, RpcResponse, SessionId};
use tokio::sync::{Notify, watch};

use crate::fit::MAX_DELTA_BYTES;
use crate::probes::{MutexGuard, profile_lock};
use crate::services::Observer;

enum Entry {
    Message(Message),
    Session(Box<Event>),
}

#[derive(Default)]
struct State {
    queue: VecDeque<Entry>,
    closed: bool,
    lost: HashSet<SessionId>,
}

/// What happened to a session event pushed to a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pushed {
    /// Queued (possibly merged with a queued event).
    Queued,
    /// The connection lost sync for this session; the subscriber should be
    /// dropped until it resubscribes.
    Lost,
    /// The connection is closed.
    Closed,
}

/// The outbound queue of one connection.
pub(crate) struct Outbound {
    state: Mutex<State>,
    notify: Notify,
    closed_tx: watch::Sender<bool>,
    capacity: usize,
    hard_limit: usize,
    observer: Arc<dyn Observer>,
}

fn event_message(e: &Event) -> Message {
    Message::Notification(RpcNotification::new(
        EVENT_METHOD,
        serde_json::to_value(e).ok(),
    ))
}

fn item_of(e: &Event) -> Option<&ItemId> {
    match &e.payload {
        EventPayload::ItemStarted(d) => Some(&d.item.id),
        EventPayload::ItemCompleted(d) => Some(&d.item.id),
        EventPayload::ItemDelta(d) => Some(&d.item_id),
        EventPayload::ItemUpdated(d) => Some(&d.item_id),
        _ => None,
    }
}

impl Outbound {
    pub(crate) fn new(capacity: usize, observer: Arc<dyn Observer>) -> Arc<Self> {
        let capacity = capacity.max(2);
        Arc::new(Self {
            state: Mutex::new(State::default()),
            notify: Notify::new(),
            closed_tx: watch::channel(false).0,
            capacity,
            hard_limit: capacity.saturating_mul(4).max(64),
            observer,
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        profile_lock!(OUTBOUND, self.state)
    }

    fn push_message(&self, m: Message) -> bool {
        let mut st = self.lock();
        if st.closed {
            return false;
        }
        if st.queue.len() >= self.hard_limit {
            tracing::warn!("closing a connection that stopped reading");
            st.queue.clear();
            drop(st);
            self.close();
            return false;
        }
        st.queue.push_back(Entry::Message(m));
        drop(st);
        self.notify.notify_one();
        true
    }

    /// Queues a response. A response over the frame limit is replaced by an
    /// `internal_error`. Returns `false` when the connection is closed.
    pub(crate) fn push_response(&self, r: RpcResponse) -> bool {
        #[cfg(server_profiling)]
        let _timer = crate::profile::RESPONSE.start();
        let size = serde_json::to_vec(&r).map_or(usize::MAX, |b| b.len());
        let r = if size > MAX_MESSAGE_BYTES {
            tracing::error!(size, "response over the frame limit");
            RpcResponse::error(
                r.id,
                ErrorObject::internal("the response would exceed the message size limit"),
            )
        } else {
            r
        };
        self.push_message(Message::Response(r))
    }

    /// Queues a server feed event.
    pub(crate) fn push_server_event(&self, e: &Event) -> bool {
        self.push_message(event_message(e))
    }

    /// Queues a session event, merging or losing sync when full.
    pub(crate) fn push_session_event(&self, e: &Event) -> Pushed {
        let Some(sid) = e.session_id.clone() else {
            return Pushed::Closed;
        };
        let mut st = self.lock();
        if st.closed {
            return Pushed::Closed;
        }
        if st.lost.contains(&sid) {
            return Pushed::Lost;
        }
        if st.queue.len() < self.capacity || try_merge(&mut st.queue, &sid, e) {
            if st.queue.len() < self.capacity {
                st.queue.push_back(Entry::Session(Box::new(e.clone())));
            }
            drop(st);
            self.notify.notify_one();
            return Pushed::Queued;
        }
        st.queue
            .retain(|en| !matches!(en, Entry::Session(ev) if ev.session_id.as_ref() == Some(&sid)));
        st.queue.push_back(Entry::Session(Box::new(Event::ephemeral(
            sid.clone(),
            e.ts,
            EventPayload::SyncLost(SyncLostData {
                reason: Some("the connection fell behind".to_owned()),
            }),
        ))));
        st.lost.insert(sid);
        drop(st);
        self.observer.sync_lost();
        self.notify.notify_one();
        Pushed::Lost
    }

    /// Discards queued events of a session and clears its lost state, just
    /// before a (re)subscribe response that covers them.
    pub(crate) fn reset_session(&self, sid: &SessionId) {
        let mut st = self.lock();
        st.queue
            .retain(|en| !matches!(en, Entry::Session(ev) if ev.session_id.as_ref() == Some(sid)));
        st.lost.remove(sid);
    }

    /// Best-effort extra windows after a successful subscribe. Only use
    /// spare capacity so a tiny queue cannot enter a resubscribe loop.
    pub(crate) fn restore_limits(
        &self,
        sid: &SessionId,
        limits: &[(ac_protocol::Timestamp, RateLimitInfo)],
    ) {
        let mut st = self.lock();
        let room = self.capacity.saturating_sub(st.queue.len());
        if st.closed || room == 0 || limits.is_empty() {
            return;
        }
        for (ts, info) in &limits[limits.len().saturating_sub(room)..] {
            let event = Event::ephemeral(
                sid.clone(),
                *ts,
                EventPayload::RateLimitUpdated(RateLimitUpdatedData { info: info.clone() }),
            );
            st.queue.push_back(Entry::Session(Box::new(event)));
        }
        drop(st);
        self.notify.notify_one();
    }

    /// Closes the queue: messages already queued are still delivered, then
    /// [`Outbound::recv`] returns `None`.
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.closed_tx.send_replace(true);
        self.notify.notify_one();
    }

    /// True once closed.
    pub(crate) fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// Resolves once the queue is closed.
    pub(crate) async fn closed(&self) {
        let mut rx = self.closed_tx.subscribe();
        let _ = rx.wait_for(|c| *c).await;
    }

    /// The next message to send, or `None` once closed and drained.
    pub(crate) async fn recv(&self) -> Option<Message> {
        loop {
            {
                let mut st = self.lock();
                if let Some(entry) = st.queue.pop_front() {
                    return Some(match entry {
                        Entry::Message(m) => m,
                        Entry::Session(e) => event_message(&e),
                    });
                }
                if st.closed {
                    return None;
                }
            }
            self.notify.notified().await;
        }
    }

    /// The next message if one is queued, without waiting.
    pub(crate) fn try_recv(&self) -> Option<Message> {
        self.lock().queue.pop_front().map(|entry| match entry {
            Entry::Message(m) => m,
            Entry::Session(e) => event_message(&e),
        })
    }
}

/// Tries to fold `e` into a queued event of the same session. `true` when it
/// did, so nothing needs to be appended.
fn try_merge(queue: &mut VecDeque<Entry>, sid: &SessionId, e: &Event) -> bool {
    let same_session =
        |en: &Entry| matches!(en, Entry::Session(ev) if ev.session_id.as_ref() == Some(sid));
    match &e.payload {
        EventPayload::ItemDelta(d) => {
            let last = queue
                .iter_mut()
                .rev()
                .filter(|en| same_session(en))
                .find_map(|en| match en {
                    Entry::Session(ev) if item_of(ev) == Some(&d.item_id) => Some(ev),
                    _ => None,
                });
            if let Some(ev) = last
                && let EventPayload::ItemDelta(q) = &mut ev.payload
                && q.channel == d.channel
                && q.text.len() + d.text.len() <= MAX_DELTA_BYTES
            {
                q.text.push_str(&d.text);
                return true;
            }
            false
        }
        EventPayload::ItemUpdated(u) => {
            let last = queue
                .iter_mut()
                .rev()
                .filter(|en| same_session(en))
                .find_map(|en| match en {
                    Entry::Session(ev) if item_of(ev) == Some(&u.item_id) => Some(ev),
                    _ => None,
                });
            let Some(ev) = last else { return false };
            match &mut ev.payload {
                // A complete body covers a queued delta or update.
                EventPayload::ItemDelta(_) | EventPayload::ItemUpdated(_)
                    if u.patch.body.is_some() =>
                {
                    let keep_status = match &ev.payload {
                        EventPayload::ItemUpdated(q) => q.patch.status.clone(),
                        _ => None,
                    };
                    **ev = e.clone();
                    if let EventPayload::ItemUpdated(n) = &mut ev.payload
                        && n.patch.status.is_none()
                    {
                        n.patch.status = keep_status;
                    }
                    true
                }
                // A status-only update folds into a queued update; it must
                // not replace a delta (the delta's text would be lost).
                EventPayload::ItemUpdated(q) => {
                    if u.patch.status.is_some() {
                        q.patch.status = u.patch.status.clone();
                    }
                    true
                }
                _ => false,
            }
        }
        EventPayload::UsageUpdated(u) => {
            let found = queue.iter_mut().rev().find_map(|en| match en {
                Entry::Session(ev) if ev.session_id.as_ref() == Some(sid) => match &ev.payload {
                    EventPayload::UsageUpdated(q) if q.turn_id == u.turn_id => Some(ev),
                    _ => None,
                },
                _ => None,
            });
            found.map(|ev| **ev = e.clone()).is_some()
        }
        EventPayload::RateLimitUpdated(update) => {
            let found = queue.iter_mut().rev().find_map(|en| match en {
                Entry::Session(ev)
                    if ev.session_id.as_ref() == Some(sid)
                        && matches!(&ev.payload, EventPayload::RateLimitUpdated(q) if q.info.limit == update.info.limit) =>
                {
                    Some(ev)
                }
                _ => None,
            });
            found.map(|ev| **ev = e.clone()).is_some()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use ac_protocol::events::ItemDeltaData;
    use ac_protocol::model::DeltaChannel;
    use ac_protocol::{Timestamp, TurnId};

    use super::*;
    use crate::services::NoopObserver;

    fn delta(sid: &SessionId, item: &ItemId, text: &str) -> Event {
        Event::ephemeral(
            sid.clone(),
            Timestamp::now(),
            EventPayload::ItemDelta(ItemDeltaData {
                item_id: item.clone(),
                channel: DeltaChannel::Text,
                text: text.to_owned(),
            }),
        )
    }

    #[test]
    fn full_queues_merge_deltas_then_lose_sync() {
        let out = Outbound::new(2, Arc::new(NoopObserver));
        let sid = SessionId::generate();
        let item = ItemId::generate();
        assert_eq!(
            out.push_session_event(&delta(&sid, &item, "a")),
            Pushed::Queued
        );
        assert_eq!(
            out.push_session_event(&delta(&sid, &item, "b")),
            Pushed::Queued
        );
        // Full: merged into the newest delta for the item.
        assert_eq!(
            out.push_session_event(&delta(&sid, &item, "c")),
            Pushed::Queued
        );
        let durable = Event::durable(
            sid.clone(),
            1,
            Timestamp::now(),
            EventPayload::TurnsRewound(ac_protocol::events::TurnsRewoundData {
                turn_ids: vec![TurnId::generate()],
                rewound_at: Timestamp::now(),
            }),
        );
        assert_eq!(out.push_session_event(&durable), Pushed::Lost);
        assert_eq!(
            out.push_session_event(&delta(&sid, &item, "d")),
            Pushed::Lost
        );
        let Some(Message::Notification(n)) = out.try_recv() else {
            panic!("expected sync.lost")
        };
        assert_eq!(n.params.unwrap()["type"], "sync.lost");
        assert!(out.try_recv().is_none());
        out.reset_session(&sid);
        assert_eq!(
            out.push_session_event(&delta(&sid, &item, "e")),
            Pushed::Queued
        );
    }

    fn update(sid: &SessionId, item: &ItemId, body: Option<&str>, status: bool) -> Event {
        use ac_protocol::model::{AgentMessageItem, ItemBody, ItemPatch, ItemStatus};
        Event::ephemeral(
            sid.clone(),
            Timestamp::now(),
            EventPayload::ItemUpdated(ac_protocol::events::ItemUpdatedData {
                item_id: item.clone(),
                patch: ItemPatch {
                    status: status.then_some(ItemStatus::InProgress),
                    body: body
                        .map(|t| ItemBody::AgentMessage(AgentMessageItem { text: t.to_owned() })),
                },
            }),
        )
    }

    fn drain(out: &Outbound) -> Vec<serde_json::Value> {
        std::iter::from_fn(|| out.try_recv())
            .map(|m| match m {
                Message::Notification(n) => n.params.unwrap(),
                _ => serde_json::Value::Null,
            })
            .collect()
    }

    #[test]
    fn a_status_only_update_never_replaces_queued_text() {
        let out = Outbound::new(2, Arc::new(NoopObserver));
        let sid = SessionId::generate();
        let item = ItemId::generate();
        let other = ItemId::generate();
        out.push_session_event(&delta(&sid, &other, "x"));
        out.push_session_event(&delta(&sid, &item, "kept"));
        // Full: a status-only update cannot fold into the delta.
        let r = out.push_session_event(&update(&sid, &item, None, true));
        assert_eq!(r, Pushed::Lost, "losing sync is fine; dropping text is not");

        let out = Outbound::new(2, Arc::new(NoopObserver));
        out.push_session_event(&delta(&sid, &other, "x"));
        out.push_session_event(&update(&sid, &item, Some("full body"), false));
        // A status-only update keeps the queued body.
        assert_eq!(
            out.push_session_event(&update(&sid, &item, None, true)),
            Pushed::Queued
        );
        let events = drain(&out);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1]["data"]["patch"]["body"]["text"], "full body");
        assert_eq!(events[1]["data"]["patch"]["status"], "in_progress");
    }

    #[test]
    fn merged_text_is_kept_in_order() {
        let out = Outbound::new(2, Arc::new(NoopObserver));
        let sid = SessionId::generate();
        let (a, b) = (ItemId::generate(), ItemId::generate());
        out.push_session_event(&delta(&sid, &a, "1"));
        out.push_session_event(&delta(&sid, &b, "x"));
        out.push_session_event(&delta(&sid, &a, "2"));
        out.push_session_event(&delta(&sid, &b, "y"));
        let texts: Vec<String> = std::iter::from_fn(|| out.try_recv())
            .map(|m| match m {
                Message::Notification(n) => n.params.unwrap()["data"]["text"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(texts, vec!["12", "xy"]);
    }
}
