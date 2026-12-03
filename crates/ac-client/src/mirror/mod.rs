//! A complete in-memory view of one session, kept up to date by applying a
//! snapshot or replay and then events and deltas (protocol.md section 8).
//!
//! The mirror is a plain reducer: it does no I/O. Feed it every
//! [`SessionUpdate`] of a [`crate::SessionSubscription`] with
//! [`SessionMirror::apply_update`] (or use [`crate::MirroredSession`], which
//! does that), and pages from `session/items` with
//! [`SessionMirror::apply_page`].
//!
//! Rules it follows:
//!
//! - Durable events apply once, in `seq` order. A repeat is ignored; a gap
//!   stops durable events from applying until the next snapshot or replay
//!   ([`SyncState::Gap`]).
//! - Unknown event types are skipped but still advance the cursor. Items of
//!   an unknown kind are kept as they are (their body is
//!   `ItemBody::Unknown`), so a client can show a neutral placeholder.
//! - An item may start in a turn that has already completed.
//! - Rewound turns stay, with `rewound_at` set.
//! - The oldest turn of a snapshot or page may be partial; older items are
//!   paged in with [`SessionMirror::older_page_params`] and
//!   [`SessionMirror::apply_page`].
//! - `sync.lost` marks the mirror [`SyncState::Lost`] until the client's
//!   resubscribe delivers a snapshot or replay.

mod apply;
mod view;

use std::collections::HashMap;

use ac_protocol::events::Event;
use ac_protocol::model::{Item, Request, Session, Turn};
use ac_protocol::sync::{
    SessionItemsResult, SessionReplay, SessionSnapshot, SessionSubscribeResult,
};
use ac_protocol::{ItemId, SessionId, TurnId};

use crate::subscription::SessionUpdate;

/// Whether the mirror is in step with the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncState {
    /// Nothing applied yet: waiting for a snapshot.
    Empty,
    /// In step: events apply as they come.
    Synced,
    /// The server sent `sync.lost`; waiting for a resubscribe.
    Lost,
    /// A durable event arrived out of order; waiting for a resubscribe.
    /// Durable events do not apply meanwhile.
    Gap {
        /// The `seq` that should have come next.
        expected: u64,
        /// The `seq` that came instead.
        got: u64,
    },
}

/// What applying one update did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// The view changed (or may have).
    Changed,
    /// Nothing to change: for example a delta for an item not held, or for
    /// one already final.
    Unchanged,
    /// A durable event already applied; ignored.
    Duplicate,
    /// An event of a type this version does not know, or one that could not
    /// be parsed: skipped, cursor advanced.
    Skipped,
    /// The mirror needs a resubscribe (`sync.lost`, a gap, or a subscribe
    /// result it cannot use). A [`crate::Client`] resubscribes by itself.
    NeedsResync,
    /// No snapshot yet: the update cannot apply.
    NotSynced,
    /// The event is for another session or the server feed.
    WrongSession,
}

/// The in-memory view of one session.
///
/// Two mirrors compare equal when they hold the same view: the property the
/// tests check is that a snapshot taken at any point followed by the rest
/// of the events gives the same mirror as all the events from the start.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionMirror {
    session_id: SessionId,
    session: Option<Session>,
    /// Ordered by `index`.
    turns: Vec<Turn>,
    /// Item ids per turn, oldest first. May hold turns the mirror has no
    /// `Turn` for (items whose turn is older than the window).
    order: HashMap<TurnId, Vec<ItemId>>,
    items: HashMap<ItemId, Item>,
    /// Oldest first.
    requests: Vec<Request>,
    cursor: Option<u64>,
    has_older: bool,
    sync: SyncState,
}

impl SessionMirror {
    /// An empty mirror for a session.
    pub fn new(session_id: SessionId) -> Self {
        Self {
            session_id,
            session: None,
            turns: Vec::new(),
            order: HashMap::new(),
            items: HashMap::new(),
            requests: Vec::new(),
            cursor: None,
            has_older: false,
            sync: SyncState::Empty,
        }
    }

    /// Applies one update from a [`crate::SessionSubscription`].
    pub fn apply_update(&mut self, update: &SessionUpdate) -> Applied {
        match update {
            SessionUpdate::Synced(result) => self.apply_subscribe_result(result),
            SessionUpdate::Event(ev) => self.apply_event(ev),
            SessionUpdate::Skipped { seq, .. } => self.skip(*seq),
            SessionUpdate::Resyncing(_) | SessionUpdate::Ended(_) => Applied::Unchanged,
        }
    }

    /// Applies a `session/subscribe` result.
    pub fn apply_subscribe_result(&mut self, result: &SessionSubscribeResult) -> Applied {
        match result {
            SessionSubscribeResult::Snapshot(s) => self.apply_snapshot(s),
            SessionSubscribeResult::Replay(r) => self.apply_replay(r),
            SessionSubscribeResult::Unknown(_) => Applied::NeedsResync,
        }
    }

    /// Replaces everything with a snapshot.
    pub fn apply_snapshot(&mut self, s: &SessionSnapshot) -> Applied {
        let mut session = s.session.clone();
        session.last_seq = s.last_seq;
        self.session = Some(session);
        self.turns.clear();
        for turn in &s.turns {
            self.upsert_turn(turn.clone());
        }
        self.order.clear();
        self.items.clear();
        for item in &s.items {
            self.upsert_item(item.clone());
        }
        for item in &s.in_flight {
            self.insert_in_flight(item.clone());
        }
        self.requests = s.requests.clone();
        self.cursor = Some(s.last_seq);
        self.has_older = s.has_older;
        self.sync = SyncState::Synced;
        Applied::Changed
    }

    /// Applies a replay: the missed durable events, then the in-progress
    /// items, which replace the held copies.
    pub fn apply_replay(&mut self, r: &SessionReplay) -> Applied {
        if self.cursor.is_none() {
            return Applied::NotSynced;
        }
        if matches!(self.sync, SyncState::Lost) {
            self.sync = SyncState::Synced;
        }
        for ev in &r.events {
            if self.apply_event(ev) == Applied::NeedsResync {
                return Applied::NeedsResync;
            }
        }
        for item in &r.in_flight {
            self.insert_in_flight(item.clone());
        }
        // Never backwards: a replay that ends before the cursor has nothing
        // the mirror lacks.
        if self.cursor.is_none_or(|c| r.last_seq > c) {
            self.set_cursor(r.last_seq);
        }
        self.sync = SyncState::Synced;
        Applied::Changed
    }

    /// Applies one event.
    pub fn apply_event(&mut self, ev: &Event) -> Applied {
        if ev.session_id.as_ref() != Some(&self.session_id) {
            return Applied::WrongSession;
        }
        if let Some(seq) = ev.seq {
            if let Some(early) = self.check_seq(seq) {
                return early;
            }
        } else if self.cursor.is_none() {
            return Applied::NotSynced;
        }
        let applied = self.apply_payload(&ev.payload);
        if let Some(seq) = ev.seq {
            self.set_cursor(seq);
        }
        applied
    }

    /// Advances the cursor past an event that could not be parsed.
    pub fn skip(&mut self, seq: Option<u64>) -> Applied {
        let Some(seq) = seq else {
            return Applied::Skipped;
        };
        if let Some(early) = self.check_seq(seq) {
            return early;
        }
        self.set_cursor(seq);
        Applied::Skipped
    }

    /// Checks a durable event's `seq` against the cursor. `Some` when the
    /// event must not apply.
    fn check_seq(&mut self, seq: u64) -> Option<Applied> {
        let Some(cursor) = self.cursor else {
            return Some(Applied::NotSynced);
        };
        if seq <= cursor {
            return Some(Applied::Duplicate);
        }
        if seq > cursor + 1 {
            self.sync = SyncState::Gap {
                expected: cursor + 1,
                got: seq,
            };
            return Some(Applied::NeedsResync);
        }
        None
    }

    fn set_cursor(&mut self, seq: u64) {
        self.cursor = Some(seq);
        if let Some(s) = &mut self.session {
            s.last_seq = seq;
        }
    }

    /// Applies a `session/items` page: older turns, items and requests are
    /// added before what is held. What is already held wins: it is newer.
    pub fn apply_page(&mut self, page: &SessionItemsResult) -> Applied {
        for turn in &page.turns {
            if self.turn(&turn.id).is_none() {
                self.upsert_turn(turn.clone());
            }
        }
        let mut older: HashMap<TurnId, Vec<ItemId>> = HashMap::new();
        for item in &page.items {
            if self.items.contains_key(&item.id) {
                continue;
            }
            older
                .entry(item.turn_id.clone())
                .or_default()
                .push(item.id.clone());
            self.items.insert(item.id.clone(), item.clone());
        }
        for (turn, mut ids) in older {
            let list = self.order.entry(turn).or_default();
            ids.append(list);
            *list = ids;
        }
        let mut requests: Vec<Request> = page
            .requests
            .iter()
            .filter(|r| self.request(&r.id).is_none())
            .cloned()
            .collect();
        requests.append(&mut self.requests);
        self.requests = requests;
        self.has_older = page.has_older;
        Applied::Changed
    }

    /// Inserts or replaces a turn, keeping `index` order.
    fn upsert_turn(&mut self, turn: Turn) {
        match self.turns.binary_search_by_key(&turn.index, |t| t.index) {
            Ok(i) => self.turns[i] = turn,
            Err(i) => self.turns.insert(i, turn),
        }
    }

    /// Inserts or replaces an item. A new item goes last in its turn.
    fn upsert_item(&mut self, item: Item) {
        let id = item.id.clone();
        let turn = item.turn_id.clone();
        match self.items.insert(id.clone(), item) {
            Some(old) if old.turn_id == turn => {}
            Some(old) => {
                if let Some(list) = self.order.get_mut(&old.turn_id) {
                    list.retain(|i| *i != id);
                }
                self.order.entry(turn).or_default().push(id);
            }
            None => self.order.entry(turn).or_default().push(id),
        }
    }

    /// Inserts or replaces an in-progress item from `in_flight`. A new one
    /// goes after the held items of its turn created no later than it, so
    /// the order matches what live `item.started` events would have given.
    fn insert_in_flight(&mut self, item: Item) {
        if self.items.contains_key(&item.id) {
            self.upsert_item(item);
            return;
        }
        let list = self.order.entry(item.turn_id.clone()).or_default();
        let pos = list
            .iter()
            .rposition(|id| {
                self.items
                    .get(id)
                    .is_some_and(|held| held.created_at <= item.created_at)
            })
            .map_or(0, |p| p + 1);
        list.insert(pos, item.id.clone());
        self.items.insert(item.id.clone(), item);
    }

    /// Inserts or replaces a request, keeping arrival order.
    fn upsert_request(&mut self, request: Request) {
        match self.requests.iter_mut().find(|r| r.id == request.id) {
            Some(held) => *held = request,
            None => self.requests.push(request),
        }
    }
}
