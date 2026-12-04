//! [`EventEmitter`]: sends a session's events while keeping the sequence
//! valid.
//!
//! A driver wraps its [`EventSender`] in an emitter and sends every event
//! through it. The emitter tracks the running turn, the items in progress
//! (applying deltas and patches, so it always knows an item's current body)
//! and the open requests, and refuses calls that would break the ordering
//! rules in [`crate::driver`] with [`EmitError::Invalid`] instead of sending
//! them. When a turn ends it completes the stragglers: items still in
//! progress are completed as `cancelled` (children before parents) and open
//! requests of the turn are withdrawn, then `turn_completed` is sent.
//!
//! The emitter is cheap to clone; clones share state, so the session object
//! and its background tasks can each hold one. Sends are serialised: the
//! internal lock is held while an event is handed to the channel, so the
//! state the emitter reports always matches what the server has been sent.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ac_protocol::driver::{
    ConfigChangedEvent, DriverError, DriverEvent, DriverItem, DriverRequest, FatalEvent,
    ItemCompletedEvent, ItemDeltaEvent, ItemStartedEvent, ItemUpdatedEvent, RateLimitEvent,
    RateLimitInfo, ReadyEvent, RequestOpenedEvent, RequestWithdrawnEvent, TurnCompletedEvent,
    TurnStartedEvent, UsageEvent,
};
use ac_protocol::model::{
    Capabilities, DeltaChannel, ItemBody, ItemPatch, ItemStatus, SessionConfig, StopReason, Usage,
    apply_delta,
};
use tokio::sync::Mutex;

use crate::driver::EventSender;

mod title;

/// Why the emitter did not send an event.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EmitError {
    /// The session is over: `fatal` was sent, the emitter was closed, or the
    /// server dropped the receiving end.
    #[error("the session's event channel is closed")]
    Closed,
    /// The event would break the ordering rules; nothing was sent.
    #[error("invalid event: {0}")]
    Invalid(String),
}

#[derive(Debug)]
struct OpenItem {
    turn: Option<String>,
    status: ItemStatus,
    parent_id: Option<String>,
    body: ItemBody,
}

#[derive(Debug)]
struct State {
    tx: EventSender,
    ready: bool,
    dead: bool,
    turn: Option<String>,
    turn_ids: HashSet<String>,
    /// Items in progress, by id, plus their start order.
    open: HashMap<String, OpenItem>,
    order: Vec<String>,
    seen_items: HashSet<String>,
    /// Open requests and the turn each was opened in.
    requests: HashMap<String, Option<String>>,
    seen_requests: HashSet<String>,
    /// True once `session_title` was sent (see [`EventEmitter::session_title`]).
    titled: bool,
}

/// Sends one session's events and keeps the sequence valid. See the module
/// documentation.
#[derive(Debug, Clone)]
pub struct EventEmitter {
    state: Arc<Mutex<State>>,
    counter: Arc<AtomicU64>,
}

fn invalid<T>(msg: impl Into<String>) -> Result<T, EmitError> {
    Err(EmitError::Invalid(msg.into()))
}

impl State {
    async fn send(&mut self, event: DriverEvent) -> Result<(), EmitError> {
        if self.dead {
            return Err(EmitError::Closed);
        }
        if self.tx.send(event).await.is_err() {
            self.dead = true;
            return Err(EmitError::Closed);
        }
        Ok(())
    }

    fn check_live(&self) -> Result<(), EmitError> {
        if self.dead {
            return Err(EmitError::Closed);
        }
        if !self.ready {
            return invalid("`ready` must be sent first");
        }
        Ok(())
    }

    fn open_item(&mut self, id: &str) -> Result<&mut OpenItem, EmitError> {
        match self.open.get_mut(id) {
            Some(item) => Ok(item),
            None => invalid(format!("item `{id}` is not in progress")),
        }
    }

    /// Completes every open item matching `which` as cancelled, newest
    /// first.
    async fn cancel_items(&mut self, which: impl Fn(&OpenItem) -> bool) -> Result<(), EmitError> {
        let ids: Vec<String> = self
            .order
            .iter()
            .rev()
            .filter(|id| self.open.get(*id).is_some_and(&which))
            .cloned()
            .collect();
        for id in ids {
            if let Some(item) = self.open.remove(&id) {
                self.order.retain(|o| o != &id);
                let done = DriverItem {
                    id,
                    parent_id: item.parent_id,
                    status: ItemStatus::Cancelled,
                    body: item.body,
                };
                self.send(ItemCompletedEvent { item: done }.into()).await?;
            }
        }
        Ok(())
    }
}

impl EventEmitter {
    /// Wraps a session's event channel.
    pub fn new(tx: EventSender) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                tx,
                ready: false,
                dead: false,
                turn: None,
                turn_ids: HashSet::new(),
                open: HashMap::new(),
                order: Vec::new(),
                seen_items: HashSet::new(),
                requests: HashMap::new(),
                seen_requests: HashSet::new(),
                titled: false,
            })),
            counter: Arc::new(AtomicU64::new(1)),
        }
    }

    /// A fresh id `"{prefix}-{n}"`, unique for this emitter and its clones.
    pub fn next_id(&self, prefix: &str) -> String {
        format!("{prefix}-{}", self.counter.fetch_add(1, Ordering::Relaxed))
    }

    /// Sends `ready`. Only once, and before anything else.
    pub async fn ready(&self, event: ReadyEvent) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        if s.ready {
            return invalid("`ready` was already sent");
        }
        s.send(event.into()).await?;
        s.ready = true;
        Ok(())
    }

    /// Sends `turn_started`. Fails while a turn runs or for a reused id.
    /// Items still open from outside a turn are completed as cancelled
    /// first.
    pub async fn turn_started(&self, turn_id: &str) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        if let Some(t) = &s.turn {
            return invalid(format!("turn `{t}` is still running"));
        }
        if s.turn_ids.contains(turn_id) {
            return invalid(format!("turn id `{turn_id}` was already used"));
        }
        s.cancel_items(|i| i.turn.is_none()).await?;
        s.send(
            TurnStartedEvent {
                turn_id: turn_id.to_owned(),
            }
            .into(),
        )
        .await?;
        s.turn_ids.insert(turn_id.to_owned());
        s.turn = Some(turn_id.to_owned());
        Ok(())
    }

    /// Ends the running turn: completes its open items as cancelled,
    /// withdraws its open requests, then sends `turn_completed`. `error` is
    /// kept only for stop reason `error` (and defaulted there when absent).
    pub async fn turn_completed(
        &self,
        stop_reason: StopReason,
        usage: Option<Usage>,
        error: Option<String>,
    ) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        let Some(turn_id) = s.turn.clone() else {
            return invalid("no turn is running");
        };
        s.cancel_items(|i| i.turn.as_deref() == Some(turn_id.as_str()))
            .await?;
        let withdraw: Vec<String> = s
            .requests
            .iter()
            .filter(|(_, t)| t.as_deref() == Some(turn_id.as_str()))
            .map(|(id, _)| id.clone())
            .collect();
        for request_id in withdraw {
            s.requests.remove(&request_id);
            s.send(RequestWithdrawnEvent { request_id }.into()).await?;
        }
        let error = match stop_reason {
            StopReason::Error => Some(error.unwrap_or_else(|| "the turn failed".to_owned())),
            _ => None,
        };
        s.send(
            TurnCompletedEvent {
                turn_id,
                stop_reason,
                usage,
                error,
            }
            .into(),
        )
        .await?;
        s.turn = None;
        Ok(())
    }

    /// Sends `item_started` for an item in progress.
    pub async fn item_started(&self, item: DriverItem) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        if matches!(item.body, ItemBody::UserMessage(_)) {
            return invalid("drivers never emit `user_message` items");
        }
        if item.status.is_final() {
            return invalid("`item_started` needs a status that is not final");
        }
        if s.seen_items.contains(&item.id) {
            return invalid(format!("item id `{}` was already used", item.id));
        }
        if let Some(p) = &item.parent_id
            && !s.seen_items.contains(p)
        {
            return invalid(format!("parent item `{p}` is unknown"));
        }
        let open = OpenItem {
            turn: s.turn.clone(),
            status: item.status.clone(),
            parent_id: item.parent_id.clone(),
            body: item.body.clone(),
        };
        let id = item.id.clone();
        s.send(ItemStartedEvent { item }.into()).await?;
        s.seen_items.insert(id.clone());
        s.order.push(id.clone());
        s.open.insert(id, open);
        Ok(())
    }

    /// Sends `item_delta`, appending to the tracked body. Fails when the
    /// item is not in progress or the channel does not fit it.
    pub async fn item_delta(
        &self,
        item_id: &str,
        channel: DeltaChannel,
        text: &str,
    ) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        let item = s.open_item(item_id)?;
        let mut body = item.body.clone();
        if !apply_delta(&mut body, &channel, text) {
            return invalid(format!(
                "channel `{channel}` does not fit item `{item_id}` ({})",
                item.body.tag()
            ));
        }
        s.send(
            ItemDeltaEvent {
                item_id: item_id.to_owned(),
                channel,
                text: text.to_owned(),
            }
            .into(),
        )
        .await?;
        s.open_item(item_id)?.body = body;
        Ok(())
    }

    /// Sends `item_updated`, merging the patch into the tracked body the way
    /// the server does. Fails for a final status or a different kind.
    pub async fn item_updated(&self, item_id: &str, patch: ItemPatch) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        if patch.status.as_ref().is_some_and(ItemStatus::is_final) {
            return invalid("a final status arrives only with `item_completed`");
        }
        if matches!(patch.body, Some(ItemBody::UserMessage(_))) {
            return invalid("drivers never emit `user_message` items");
        }
        let item = s.open_item(item_id)?;
        let (mut status, mut body) = (item.status.clone(), item.body.clone());
        if !patch.merge_driver(&mut status, &mut body) {
            return invalid(format!("patch for `{item_id}` changes the item's kind"));
        }
        s.send(
            ItemUpdatedEvent {
                item_id: item_id.to_owned(),
                patch,
            }
            .into(),
        )
        .await?;
        let item = s.open_item(item_id)?;
        item.status = status;
        item.body = body;
        Ok(())
    }

    /// Sends `item_completed` with the given final item. An item never
    /// started is allowed (it starts and finishes at once); a status that is
    /// not final is sent as `completed`.
    pub async fn item_completed(&self, mut item: DriverItem) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        if matches!(item.body, ItemBody::UserMessage(_)) {
            return invalid("drivers never emit `user_message` items");
        }
        let was_open = s.open.contains_key(&item.id);
        if !was_open && s.seen_items.contains(&item.id) {
            return invalid(format!("item `{}` was already completed", item.id));
        }
        if let Some(open) = s.open.get(&item.id)
            && open.body.tag() != item.body.tag()
        {
            return invalid(format!("item `{}` changed kind", item.id));
        }
        item.normalize_completed();
        let id = item.id.clone();
        s.send(ItemCompletedEvent { item }.into()).await?;
        s.seen_items.insert(id.clone());
        s.open.remove(&id);
        s.order.retain(|o| o != &id);
        Ok(())
    }

    /// Completes an item in progress with its tracked body (everything sent
    /// so far, deltas included) and the given final status.
    pub async fn complete_item(&self, item_id: &str, status: ItemStatus) -> Result<(), EmitError> {
        let item = self.item(item_id).await;
        let Some(mut item) = item else {
            return invalid(format!("item `{item_id}` is not in progress"));
        };
        item.status = status;
        self.item_completed(item).await
    }

    /// The current state of an item in progress, as the server sees it.
    pub async fn item(&self, item_id: &str) -> Option<DriverItem> {
        let s = self.state.lock().await;
        s.open.get(item_id).map(|i| DriverItem {
            id: item_id.to_owned(),
            parent_id: i.parent_id.clone(),
            status: i.status.clone(),
            body: i.body.clone(),
        })
    }

    /// Sends `request_opened`. Fails for a reused id or an unknown item.
    pub async fn request_opened(&self, request: DriverRequest) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        if s.seen_requests.contains(&request.id) {
            return invalid(format!("request id `{}` was already used", request.id));
        }
        if let Some(item) = &request.item_id
            && !s.seen_items.contains(item)
        {
            return invalid(format!("request names unknown item `{item}`"));
        }
        let (id, turn) = (request.id.clone(), s.turn.clone());
        s.send(RequestOpenedEvent { request }.into()).await?;
        s.seen_requests.insert(id.clone());
        s.requests.insert(id, turn);
        Ok(())
    }

    /// Sends `request_withdrawn` for an open request.
    pub async fn request_withdrawn(&self, request_id: &str) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        if !s.requests.contains_key(request_id) {
            return invalid(format!("request `{request_id}` is not open"));
        }
        s.send(
            RequestWithdrawnEvent {
                request_id: request_id.to_owned(),
            }
            .into(),
        )
        .await?;
        s.requests.remove(request_id);
        Ok(())
    }

    /// Records that the server resolved a request (no event). Returns
    /// `false` when it was not open.
    pub async fn request_resolved(&self, request_id: &str) -> bool {
        self.state
            .lock()
            .await
            .requests
            .remove(request_id)
            .is_some()
    }

    /// True when the request is open.
    pub async fn is_request_open(&self, request_id: &str) -> bool {
        self.state.lock().await.requests.contains_key(request_id)
    }

    /// Sends `usage` (per-turn running totals).
    pub async fn usage(&self, usage: Usage) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        s.send(UsageEvent { usage }.into()).await
    }

    /// Sends `rate_limit`.
    pub async fn rate_limit(&self, info: RateLimitInfo) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        s.send(RateLimitEvent { info }.into()).await
    }

    /// Sends `config_changed` with the complete configuration and, when
    /// they changed, the complete capabilities.
    pub async fn config_changed(
        &self,
        config: SessionConfig,
        capabilities: Option<Capabilities>,
    ) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        s.send(
            ConfigChangedEvent {
                config,
                capabilities,
            }
            .into(),
        )
        .await
    }

    /// Sends `fatal`; nothing can be sent afterwards.
    pub async fn fatal(&self, error: DriverError) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        let r = s.send(FatalEvent { error }.into()).await;
        s.dead = true;
        r
    }

    /// Marks the session over without sending anything (after `close`).
    pub async fn close(&self) {
        self.state.lock().await.dead = true;
    }

    /// Sends an event with no checks and no tracking, even after `fatal` or
    /// `close`. An escape hatch for adapters that forward events checked
    /// elsewhere, and for deliberately broken test sequences.
    pub async fn send_raw(&self, event: DriverEvent) -> Result<(), EmitError> {
        let s = self.state.lock().await;
        s.tx.send(event).await.map_err(|_| EmitError::Closed)
    }

    /// True once `fatal` was sent, the emitter was closed or the channel
    /// dropped.
    pub async fn is_dead(&self) -> bool {
        self.state.lock().await.dead
    }

    /// The running turn's id, if any. Becomes `None` in the same step that
    /// sends `turn_completed`.
    pub async fn current_turn(&self) -> Option<String> {
        self.state.lock().await.turn.clone()
    }
}
