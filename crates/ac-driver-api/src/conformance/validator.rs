//! [`Validator`]: checks one session's event sequence against the rules in
//! [`crate::driver`].

use std::collections::{HashMap, HashSet};

use ac_protocol::driver::{DriverEvent, DriverItem};
use ac_protocol::model::{
    Capabilities, ItemBody, ItemStatus, Reasoning, RequestBody, StopReason, ToolKind, apply_delta,
};

use super::rules::{Rule, Violation};
use super::title::TitleCheck;
use super::usage::UsageCheck;

/// Checks one session's events, fed in order with [`Validator::event`].
///
/// Feed the calls the server made too, where known: [`Validator::start_turn_called`]
/// enables the "turns start only when asked" rule, [`Validator::request_resolved`]
/// keeps the request lifecycle exact, and [`Validator::closed`] makes any
/// later event a violation. For a recorded sequence without calls, use
/// [`check_events`].
///
/// Capability rules use the capabilities given to [`Validator::new`], then
/// whatever `ready` and `config_changed` events carry. With none known,
/// capability rules are skipped.
#[derive(Debug, Default)]
pub struct Validator {
    caps: Option<Capabilities>,
    track_calls: bool,
    pending_starts: usize,
    index: usize,
    violations: Vec<Violation>,
    ready: bool,
    missing_ready_reported: bool,
    ended: Option<&'static str>,
    turn: Option<String>,
    turn_ids: HashSet<String>,
    items: HashMap<String, ItemState>,
    requests: HashMap<String, bool>,
    usage: UsageCheck,
    title: TitleCheck,
}

#[derive(Debug)]
struct ItemState {
    open: bool,
    in_turn: bool,
    status: ItemStatus,
    body: ItemBody,
}

/// Checks a recorded sequence for one session. `caps` are the capabilities
/// `open` returned, when known.
pub fn check_events<'a>(
    events: impl IntoIterator<Item = &'a DriverEvent>,
    caps: Option<&Capabilities>,
) -> Vec<Violation> {
    let mut v = Validator::new(caps.cloned());
    for e in events {
        v.event(e);
    }
    v.finish()
}

impl Validator {
    /// A validator for a session whose opening capabilities are `caps`
    /// (`None` when unknown).
    pub fn new(caps: Option<Capabilities>) -> Self {
        Self {
            caps,
            ..Self::default()
        }
    }

    /// Records that the server is calling `start_turn`; feed it before the
    /// events the call produces. From the first call on, every
    /// `turn_started` must answer one.
    pub fn start_turn_called(&mut self) {
        self.track_calls = true;
        self.pending_starts += 1;
    }

    /// Records that a `start_turn` call recorded with
    /// [`Validator::start_turn_called`] failed, so it started no turn.
    pub fn start_turn_failed(&mut self) {
        self.pending_starts = self.pending_starts.saturating_sub(1);
    }

    /// Records that the server resolved a request.
    pub fn request_resolved(&mut self, request_id: &str) {
        match self.requests.get_mut(request_id) {
            Some(open @ true) => *open = false,
            _ => self.violate(
                Rule::RequestLifecycle,
                format!("resolved request `{request_id}`, which is not open"),
            ),
        }
    }

    /// Records that `close` returned: any later event is a violation.
    pub fn closed(&mut self) {
        if self.ended.is_none() {
            self.ended = Some("close");
        }
    }

    /// The violations found so far.
    pub fn violations(&self) -> &[Violation] {
        &self.violations
    }

    /// True while a turn is running.
    pub fn turn_running(&self) -> bool {
        self.turn.is_some()
    }

    /// Ends the sequence: reports a turn or items left open (unless the
    /// session ended with `fatal`) and returns every violation.
    pub fn finish(mut self) -> Vec<Violation> {
        if self.ended != Some("fatal") {
            if let Some(t) = self.turn.clone() {
                self.violate(
                    Rule::TurnNotCompleted,
                    format!("turn `{t}` never completed"),
                );
            }
            let mut open: Vec<&String> = self
                .items
                .iter()
                .filter(|(_, i)| i.open)
                .map(|(id, _)| id)
                .collect();
            open.sort();
            let msg = open
                .iter()
                .map(|s| format!("`{s}`"))
                .collect::<Vec<_>>()
                .join(", ");
            if !open.is_empty() {
                self.violate(
                    Rule::ItemNotCompleted,
                    format!("items never completed: {msg}"),
                );
            }
        }
        self.violations
    }

    pub(super) fn violate(&mut self, rule: Rule, message: impl Into<String>) {
        self.violations.push(Violation {
            index: self.index,
            rule,
            message: message.into(),
        });
    }

    fn caps(&self) -> Option<&Capabilities> {
        self.caps.as_ref()
    }

    /// Feeds the next event.
    pub fn event(&mut self, event: &DriverEvent) {
        if let Some(why) = self.ended {
            self.violate(Rule::AfterEnd, format!("`{}` after `{why}`", event.tag()));
        }
        if !self.ready && !self.missing_ready_reported && !matches!(event, DriverEvent::Ready(_)) {
            self.violate(
                Rule::ReadyFirst,
                format!("`{}` before `ready`", event.tag()),
            );
            self.missing_ready_reported = true;
        }
        match event {
            DriverEvent::Ready(r) => {
                if self.ready {
                    self.violate(Rule::ReadyFirst, "`ready` sent more than once");
                }
                self.ready = true;
                if let Some(c) = &r.capabilities {
                    self.caps = Some(c.clone());
                }
            }
            DriverEvent::TurnStarted(t) => self.turn_started(&t.turn_id),
            DriverEvent::ItemStarted(e) => self.item_started(&e.item),
            DriverEvent::ItemDelta(d) => {
                let Some(item) = self.open_item(&d.item_id, "item_delta") else {
                    return self.advance();
                };
                let mut body = item.body.clone();
                if apply_delta(&mut body, &d.channel, &d.text) {
                    item.body = body;
                } else {
                    let kind = item.body.tag().to_owned();
                    self.violate(
                        Rule::DeltaChannel,
                        format!(
                            "channel `{}` does not fit item `{}` ({kind})",
                            d.channel, d.item_id
                        ),
                    );
                }
            }
            DriverEvent::ItemUpdated(u) => {
                if matches!(u.patch.body, Some(ItemBody::UserMessage(_))) {
                    self.violate(Rule::UserMessage, "patch with a `user_message` body");
                }
                if u.patch.status.as_ref().is_some_and(ItemStatus::is_final) {
                    self.violate(
                        Rule::InvalidPatch,
                        format!("update of `{}` sets a final status", u.item_id),
                    );
                }
                let Some(item) = self.open_item(&u.item_id, "item_updated") else {
                    return self.advance();
                };
                let (mut status, mut body) = (item.status.clone(), item.body.clone());
                if u.patch.merge_driver(&mut status, &mut body) {
                    item.status = status;
                    item.body = body;
                } else {
                    self.violate(
                        Rule::InvalidPatch,
                        format!("update of `{}` changes its kind", u.item_id),
                    );
                }
            }
            DriverEvent::ItemCompleted(e) => self.item_completed(&e.item),
            DriverEvent::RequestOpened(r) => {
                let req = &r.request;
                if self.requests.contains_key(&req.id) {
                    self.violate(Rule::DuplicateId, format!("request id `{}` reused", req.id));
                }
                if let Some(item) = &req.item_id
                    && !self.items.contains_key(item)
                {
                    self.violate(
                        Rule::UnknownItem,
                        format!("request `{}` names unknown item `{item}`", req.id),
                    );
                }
                if matches!(req.body, RequestBody::Question(_))
                    && self.caps().is_some_and(|c| !c.questions)
                {
                    self.violate(
                        Rule::Capability,
                        "question request without the `questions` capability",
                    );
                }
                self.requests.insert(req.id.clone(), true);
            }
            DriverEvent::RequestWithdrawn(w) => match self.requests.get_mut(&w.request_id) {
                Some(open @ true) => *open = false,
                _ => self.violate(
                    Rule::RequestLifecycle,
                    format!("withdrew request `{}`, which is not open", w.request_id),
                ),
            },
            DriverEvent::Usage(u) => {
                let usage = u.usage.clone();
                self.check_usage(&usage, false);
            }
            DriverEvent::RateLimit(_) => {
                if self.caps().is_some_and(|c| !c.rate_limits) {
                    self.violate(
                        Rule::Capability,
                        "`rate_limit` without the `rate_limits` capability",
                    );
                }
            }
            DriverEvent::ConfigChanged(c) => {
                if let Some(caps) = &c.capabilities {
                    self.caps = Some(caps.clone());
                }
                if let (Some(mode), Some(caps)) = (&c.config.permission_mode, self.caps()) {
                    let ok = caps.permission_modes.is_empty()
                        || caps.permission_modes.contains(mode)
                        || *mode == ac_protocol::model::PermissionMode::Ask;
                    if !ok {
                        self.violate(
                            Rule::Capability,
                            format!("permission mode `{mode}` is not declared"),
                        );
                    }
                }
            }
            DriverEvent::SessionTitle(t) => {
                let caps = self.caps.clone();
                for (rule, msg) in self.title.check(t, caps.as_ref()) {
                    self.violate(rule, msg);
                }
            }
            DriverEvent::TurnCompleted(t) => self.turn_completed(t),
            DriverEvent::Fatal(_) => {
                if self.ended.is_none() {
                    self.ended = Some("fatal");
                }
            }
            DriverEvent::Unknown(u) => {
                let tag = u.tag.clone();
                self.violate(Rule::UnknownEvent, format!("unknown event type `{tag}`"));
            }
        }
        self.advance();
    }

    fn advance(&mut self) {
        self.index += 1;
    }

    fn open_item(&mut self, id: &str, what: &str) -> Option<&mut ItemState> {
        if self.items.get(id).is_some_and(|i| i.open) {
            return self.items.get_mut(id);
        }
        let msg = format!("`{what}` for item `{id}`, which is not in progress");
        self.violate(Rule::UnknownItem, msg);
        None
    }

    fn turn_started(&mut self, turn_id: &str) {
        if self.track_calls {
            if self.pending_starts == 0 {
                self.violate(
                    Rule::TurnNotRequested,
                    format!("turn `{turn_id}` started without `start_turn`"),
                );
            } else {
                self.pending_starts -= 1;
            }
        }
        if let Some(t) = &self.turn {
            let msg = format!("turn `{turn_id}` started while `{t}` runs");
            self.violate(Rule::TurnOverlap, msg);
        }
        if !self.turn_ids.insert(turn_id.to_owned()) {
            self.violate(Rule::DuplicateId, format!("turn id `{turn_id}` reused"));
        }
        let stragglers = self.open_ids(|i| !i.in_turn);
        if !stragglers.is_empty() {
            self.violate(
                Rule::ItemNotCompleted,
                format!("turn started with items from outside a turn open: {stragglers}"),
            );
        }
        self.turn = Some(turn_id.to_owned());
        self.usage.turn_started();
    }

    fn turn_completed(&mut self, t: &ac_protocol::driver::TurnCompletedEvent) {
        match self.turn.take() {
            None => self.violate(
                Rule::TurnMismatch,
                format!("`turn_completed` for `{}` with no turn running", t.turn_id),
            ),
            Some(running) if running != t.turn_id => self.violate(
                Rule::TurnMismatch,
                format!(
                    "`turn_completed` for `{}` while `{running}` runs",
                    t.turn_id
                ),
            ),
            Some(_) => {}
        }
        let open = self.open_ids(|i| i.in_turn);
        if !open.is_empty() {
            self.violate(
                Rule::ItemNotCompleted,
                format!("turn `{}` ended with items in progress: {open}", t.turn_id),
            );
        }
        let is_error = t.stop_reason == StopReason::Error;
        if is_error && t.error.is_none() {
            self.violate(Rule::StopReasonError, "stop reason `error` without `error`");
        }
        if !is_error && t.error.is_some() {
            self.violate(
                Rule::StopReasonError,
                format!("`error` set with stop reason `{}`", t.stop_reason),
            );
        }
        if let Some(u) = &t.usage {
            self.check_usage(u, true);
        }
        let caps = self.caps.clone();
        if let Some(msg) = self.usage.turn_completed(caps.as_ref()) {
            self.violate(Rule::UsageNotPerTurn, msg);
        }
        // Items of the finished turn are no longer "in turn" for the next.
        for item in self.items.values_mut() {
            item.in_turn = false;
        }
    }

    fn open_ids(&self, which: impl Fn(&ItemState) -> bool) -> String {
        let mut ids: Vec<&String> = self
            .items
            .iter()
            .filter(|(_, i)| i.open && which(i))
            .map(|(id, _)| id)
            .collect();
        ids.sort();
        ids.iter()
            .map(|s| format!("`{s}`"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn check_item_kind(&mut self, item: &DriverItem) {
        let Some(caps) = self.caps.clone() else {
            if matches!(item.body, ItemBody::UserMessage(_)) {
                self.violate(Rule::UserMessage, "drivers never emit `user_message` items");
            }
            return;
        };
        match &item.body {
            ItemBody::UserMessage(_) => {
                self.violate(Rule::UserMessage, "drivers never emit `user_message` items");
            }
            ItemBody::Reasoning(_) if caps.reasoning == Reasoning::None => self.violate(
                Rule::Capability,
                "`reasoning` item with the `reasoning: none` capability",
            ),
            ItemBody::Plan(_) if !caps.plan => {
                self.violate(
                    Rule::Capability,
                    "`plan` item without the `plan` capability",
                );
            }
            ItemBody::ToolCall(t) if t.tool.kind == ToolKind::Subagent && !caps.subagents => self
                .violate(
                    Rule::Capability,
                    "`subagent` tool call without the `subagents` capability",
                ),
            _ => {}
        }
    }

    fn item_started(&mut self, item: &DriverItem) {
        self.check_item_kind(item);
        if item.status.is_final() {
            self.violate(
                Rule::ItemStatus,
                format!(
                    "item `{}` started with final status `{}`",
                    item.id, item.status
                ),
            );
        }
        if self.items.contains_key(&item.id) {
            self.violate(Rule::DuplicateId, format!("item id `{}` reused", item.id));
            return;
        }
        self.check_parent(item);
        let state = ItemState {
            open: true,
            in_turn: self.turn.is_some(),
            status: item.status.clone(),
            body: item.body.clone(),
        };
        self.items.insert(item.id.clone(), state);
    }

    fn check_parent(&mut self, item: &DriverItem) {
        if let Some(p) = &item.parent_id
            && !self.items.contains_key(p)
        {
            let msg = format!("item `{}` names unknown parent `{p}`", item.id);
            self.violate(Rule::UnknownItem, msg);
        }
    }

    fn item_completed(&mut self, item: &DriverItem) {
        match self.items.get_mut(&item.id) {
            Some(state) if state.open => {
                state.open = false;
                if state.body.tag() != item.body.tag() {
                    let msg = format!("item `{}` completed with another kind", item.id);
                    self.violate(Rule::InvalidPatch, msg);
                }
            }
            Some(_) => {
                let msg = format!("item `{}` completed twice", item.id);
                self.violate(Rule::DuplicateId, msg);
            }
            None => {
                // Started and finished at once.
                self.check_item_kind(item);
                self.check_parent(item);
                let state = ItemState {
                    open: false,
                    in_turn: self.turn.is_some(),
                    status: item.status.clone(),
                    body: item.body.clone(),
                };
                self.items.insert(item.id.clone(), state);
            }
        }
    }

    fn check_usage(&mut self, usage: &ac_protocol::model::Usage, final_: bool) {
        let caps = self.caps.clone();
        for (rule, msg) in self.usage.check(usage, caps.as_ref(), final_) {
            self.violate(rule, msg);
        }
    }
}
