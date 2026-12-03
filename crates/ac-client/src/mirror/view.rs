//! Reading the mirror.

use ac_protocol::model::{
    Item, Request, RequestStatus, Session, SessionStatus, Turn, TurnStatus, Usage,
};
use ac_protocol::sync::SessionItemsParams;
use ac_protocol::{ItemId, RequestId, SessionId, TurnId};

use super::{SessionMirror, SyncState};

impl SessionMirror {
    /// The session's id.
    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    /// The session, once a snapshot has arrived.
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// The session's status.
    pub fn status(&self) -> Option<&SessionStatus> {
        self.session.as_ref().map(|s| &s.status)
    }

    /// The session's usage totals.
    pub fn usage(&self) -> Option<&Usage> {
        self.session.as_ref().map(|s| &s.usage)
    }

    /// The last `seq` applied: pass it as `after_seq` to resubscribe.
    pub fn last_seq(&self) -> Option<u64> {
        self.cursor
    }

    /// Whether the mirror is in step with the server.
    pub fn sync_state(&self) -> &SyncState {
        &self.sync
    }

    /// True when older turns or items exist on the server. The oldest held
    /// turn may then be partial.
    pub fn has_older(&self) -> bool {
        self.has_older
    }

    /// The held turns, oldest first, rewound ones included.
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    /// One held turn.
    pub fn turn(&self, id: &TurnId) -> Option<&Turn> {
        self.turns.iter().find(|t| t.id == *id)
    }

    /// The running turn, if any. A turn with an unknown status counts as
    /// ended.
    pub fn running_turn(&self) -> Option<&Turn> {
        self.turns
            .iter()
            .rev()
            .find(|t| t.status == TurnStatus::Running)
    }

    /// Live usage of the running turn (updated by `usage.updated`).
    pub fn live_usage(&self) -> Option<&Usage> {
        self.running_turn().map(|t| &t.usage)
    }

    /// The ids of a turn's held items, oldest first.
    pub fn item_ids(&self, turn: &TurnId) -> &[ItemId] {
        self.order.get(turn).map_or(&[], Vec::as_slice)
    }

    /// A turn's held items, oldest first.
    pub fn items(&self, turn: &TurnId) -> impl Iterator<Item = &Item> {
        self.item_ids(turn)
            .iter()
            .filter_map(|id| self.items.get(id))
    }

    /// One held item.
    pub fn item(&self, id: &ItemId) -> Option<&Item> {
        self.items.get(id)
    }

    /// Every held item in display order: by turn, then oldest first. Items
    /// whose turn is not held come last.
    pub fn all_items(&self) -> impl Iterator<Item = &Item> {
        let held = self.turns.iter().flat_map(|t| self.items(&t.id));
        let orphans = self
            .order
            .iter()
            .filter(|(turn, _)| self.turn(turn).is_none())
            .flat_map(|(_, ids)| ids.iter().filter_map(|id| self.items.get(id)));
        held.chain(orphans)
    }

    /// Items still in progress (an unknown status counts as in progress).
    pub fn in_progress(&self) -> impl Iterator<Item = &Item> {
        self.all_items().filter(|i| !i.status.is_final())
    }

    /// Every held request, oldest first.
    pub fn requests(&self) -> &[Request] {
        &self.requests
    }

    /// One held request.
    pub fn request(&self, id: &RequestId) -> Option<&Request> {
        self.requests.iter().find(|r| r.id == *id)
    }

    /// Requests waiting for an answer.
    pub fn open_requests(&self) -> impl Iterator<Item = &Request> {
        self.requests
            .iter()
            .filter(|r| r.status == RequestStatus::Open)
    }

    /// The oldest held item: the `before_item` cursor for paging back.
    pub fn oldest_item(&self) -> Option<&ItemId> {
        self.turns.iter().find_map(|t| self.item_ids(&t.id).first())
    }

    /// Params for `session/items` to page further back, or `None` when
    /// nothing older exists.
    pub fn older_page_params(&self, limit: Option<u32>) -> Option<SessionItemsParams> {
        if !self.has_older {
            return None;
        }
        let (before_item, before_turn) = match self.oldest_item() {
            Some(item) => (Some(item.clone()), None),
            None => (None, Some(self.turns.first()?.id.clone())),
        };
        Some(SessionItemsParams {
            session_id: self.session_id.clone(),
            before_turn,
            before_item,
            limit,
        })
    }
}
