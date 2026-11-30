//! The read path for history: `session/subscribe` snapshots,
//! `session/items` pages and `session/item`.
//!
//! # Which items the store returns
//!
//! Snapshots and pages contain only items whose stored status is **not**
//! `in_progress`. Items still in progress belong to the session actor, which
//! holds them in memory and passes them as `in_flight`;
//! [`SnapshotData::into_snapshot`] adds them and removes any duplicate.
//! [`Store::session_item`] and [`Store::turn_items`] return items of any
//! status, and [`Store::in_progress_items`] lists the in-progress ones (for
//! example to expire them after a crash).
//!
//! # Byte budget
//!
//! `max_bytes` bounds the sum of the JSON sizes of the values the store
//! returns (session, turns, items, requests). The caller subtracts what it
//! adds itself (`in_flight`, the JSON-RPC envelope) before asking. The
//! newest turn and its newest item are always returned, even when they alone
//! exceed the budget; `bytes` tells the caller by how much.

use ac_protocol::model::{ContentBlock, Item, ItemBody, Request, Session, Turn};
use ac_protocol::sync::{SessionItemsResult, SessionSnapshot};
use ac_protocol::{ItemId, SessionId, TurnId};
use rusqlite::{Connection, OptionalExtension, params};

use crate::codec::{byte_len, to_json};
use crate::error::{Error, Result};
use crate::handle::Store;
use crate::rows::{self, collect_data, item_from_data, request_from_data, turn_from_data};

/// Default number of turns in a snapshot or page (protocol default).
pub const DEFAULT_WINDOW_TURNS: u32 = 50;

/// Whether image data in `user_message` items is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageData {
    /// Return images with their `data`.
    #[default]
    Keep,
    /// Leave `data` out of every image block (keeping `size`), and measure
    /// the items without it. Clients fetch the full item with `session/item`.
    Omit,
}

/// How much history a snapshot or page may return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// The maximum number of turns. At least 1 is used.
    pub turns: u32,
    /// The byte budget for the returned values (see the module docs).
    pub max_bytes: u64,
    /// Whether image data is kept.
    pub images: ImageData,
}

impl Default for Window {
    /// 50 turns, `MAX_MESSAGE_BYTES`, images kept.
    fn default() -> Self {
        Self {
            turns: DEFAULT_WINDOW_TURNS,
            max_bytes: ac_protocol::framing::MAX_MESSAGE_BYTES as u64,
            images: ImageData::Keep,
        }
    }
}

/// The stored part of a `session/subscribe` snapshot, read in one consistent
/// transaction.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotData {
    /// The session, with `last_seq` matching the rest of the data.
    pub session: Session,
    /// The most recent turns, oldest first, rewound turns included. The
    /// oldest may be partial.
    pub turns: Vec<Turn>,
    /// Items of those turns that are not in progress, in creation order.
    pub items: Vec<Item>,
    /// Requests of those turns plus every open request, oldest first.
    pub requests: Vec<Request>,
    /// The `seq` of the last durable event reflected in this data.
    pub last_seq: u64,
    /// True when older turns or items exist.
    pub has_older: bool,
    /// The JSON size of session, turns, items and requests.
    pub bytes: u64,
}

impl SnapshotData {
    /// The protocol snapshot with the actor's in-progress items. Any item of
    /// `in_flight` is removed from `items`, so an item appears in exactly one
    /// of the two lists.
    pub fn into_snapshot(self, in_flight: Vec<Item>) -> SessionSnapshot {
        let mut items = self.items;
        items.retain(|i| !in_flight.iter().any(|f| f.id == i.id));
        SessionSnapshot {
            session: self.session,
            turns: self.turns,
            items,
            requests: self.requests,
            in_flight,
            last_seq: self.last_seq,
            has_older: self.has_older,
        }
    }
}

/// Where a `session/items` page starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageCursor {
    /// Items older than this item: the rest of its own turn, then older
    /// turns.
    BeforeItem(ItemId),
    /// Turns older than this turn.
    BeforeTurn(TurnId),
}

/// One `session/items` page.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemsPage {
    /// The turns of the returned items, oldest first; the oldest may be
    /// partial.
    pub turns: Vec<Turn>,
    /// The items, in creation order.
    pub items: Vec<Item>,
    /// Every request of those turns, oldest first.
    pub requests: Vec<Request>,
    /// True when older turns or items exist.
    pub has_older: bool,
    /// The JSON size of turns, items and requests.
    pub bytes: u64,
}

impl ItemsPage {
    /// The protocol result.
    pub fn into_result(self) -> SessionItemsResult {
        SessionItemsResult {
            turns: self.turns,
            items: self.items,
            requests: self.requests,
            has_older: self.has_older,
        }
    }
}

struct Walked {
    turns: Vec<Turn>,
    items: Vec<Item>,
    requests: Vec<Request>,
    has_older: bool,
    used: u64,
}

/// Walks `turns` (newest first), adding each turn, its requests and its
/// items newest first, until the budget is spent.
fn walk(
    c: &Connection,
    turns: Vec<(Turn, i64)>,
    first_turn_bound: Option<i64>,
    budget: u64,
    mut used: u64,
    images: ImageData,
    skip_open_requests: bool,
) -> Result<Walked> {
    let mut out_turns: Vec<Turn> = Vec::new();
    let mut out_items: Vec<Item> = Vec::new();
    let mut out_requests: Vec<Request> = Vec::new();
    // (turn id, oldest included item pos) of the oldest turn included.
    let mut oldest: Option<(Turn, Option<i64>)> = None;
    let mut stopped = false;
    'turns: for (i, (turn, turn_bytes)) in turns.into_iter().enumerate() {
        let bound = if i == 0 { first_turn_bound } else { None };
        let reqs = turn_requests(c, &turn.id, skip_open_requests)?;
        let req_bytes: u64 = reqs.iter().map(|(_, b)| *b).sum();
        let bound_pos = bound.unwrap_or(i64::MAX);
        if bound.is_some() {
            let any_older: bool = c
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM item WHERE turn_id = ?1 \
                     AND status <> 'in_progress' AND pos < ?2)",
                )?
                .query_row(params![turn.id.as_str(), bound_pos], |r| r.get(0))?;
            if !any_older {
                // The cursor item's turn has nothing older: start at the next turn.
                continue;
            }
        }
        let cost = nonneg(turn_bytes) + req_bytes;
        if !out_turns.is_empty() && used + cost > budget {
            stopped = true;
            break;
        }
        used += cost;
        out_turns.push(turn.clone());
        out_requests.extend(reqs.into_iter().map(|(r, _)| r));
        let mut oldest_pos = None;
        let mut turn_items = Vec::new();
        let mut st = c.prepare_cached(
            "SELECT pos, id, kind, bytes, data FROM item \
             WHERE turn_id = ?1 AND status <> 'in_progress' AND pos < ?2 ORDER BY pos DESC",
        )?;
        let mut rows = st.query(params![turn.id.as_str(), bound_pos])?;
        while let Some(r) = rows.next()? {
            let pos: i64 = r.get(0)?;
            let key: String = r.get(1)?;
            let kind: String = r.get(2)?;
            let stored: i64 = r.get(3)?;
            let data: String = r.get(4)?;
            let mut item = item_from_data(&key, &data)?;
            let size =
                if images == ImageData::Omit && kind == "user_message" && omit_images(&mut item) {
                    byte_len(&to_json("item", &item)?)
                } else {
                    stored
                };
            let size = nonneg(size);
            if (!out_items.is_empty() || !turn_items.is_empty()) && used + size > budget {
                stopped = true;
                oldest = Some((turn, oldest_pos));
                out_items.extend(turn_items.into_iter().rev());
                break 'turns;
            }
            used += size;
            oldest_pos = Some(pos);
            turn_items.push(item);
        }
        out_items.extend(turn_items.into_iter().rev());
        oldest = Some((turn, oldest_pos));
    }
    let has_older = match &oldest {
        None => false,
        Some(_) if stopped => true,
        Some((turn, pos)) => {
            let older_turn: bool = c
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM turn WHERE session_id = ?1 AND idx < ?2)",
                )?
                .query_row(
                    params![turn.session_id.as_str(), i64::from(turn.index)],
                    |r| r.get(0),
                )?;
            let older_item = match pos {
                Some(pos) => c
                    .prepare_cached(
                        "SELECT EXISTS(SELECT 1 FROM item WHERE turn_id = ?1 \
                         AND status <> 'in_progress' AND pos < ?2)",
                    )?
                    .query_row(params![turn.id.as_str(), pos], |r| r.get(0))?,
                None => false,
            };
            older_turn || older_item
        }
    };
    // Items were collected newest turn first; restore creation order.
    out_turns.reverse();
    let order: Vec<&TurnId> = out_turns.iter().map(|t| &t.id).collect();
    out_items.sort_by_key(|it| order.iter().position(|t| **t == it.turn_id));
    out_requests.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    Ok(Walked {
        turns: out_turns,
        items: out_items,
        requests: out_requests,
        has_older,
        used,
    })
}

fn nonneg(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

/// Removes image data from a user message. True when anything was removed.
fn omit_images(item: &mut Item) -> bool {
    let ItemBody::UserMessage(m) = &mut item.body else {
        return false;
    };
    let mut changed = false;
    for block in &mut m.content {
        if let ContentBlock::Image(img) = block
            && img.data.is_some()
        {
            img.data = None;
            changed = true;
        }
    }
    changed
}

fn turn_requests(c: &Connection, tid: &TurnId, skip_open: bool) -> Result<Vec<(Request, u64)>> {
    let mut st = c.prepare_cached(
        "SELECT id, data, bytes, status FROM request WHERE turn_id = ?1 ORDER BY created_ms, id",
    )?;
    let mut rows = st.query([tid.as_str()])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let status: String = r.get(3)?;
        if skip_open && status == "open" {
            continue;
        }
        let key: String = r.get(0)?;
        let data: String = r.get(1)?;
        out.push((request_from_data(&key, &data)?, nonneg(r.get(2)?)));
    }
    Ok(out)
}

/// Turns of a session with `idx <= max_idx` (or all), newest first.
fn turns_desc(
    c: &Connection,
    sid: &SessionId,
    below: Option<u32>,
    limit: u32,
) -> Result<Vec<(Turn, i64)>> {
    let mut st = c.prepare_cached(
        "SELECT id, data, bytes FROM turn WHERE session_id = ?1 AND idx < ?2 \
         ORDER BY idx DESC LIMIT ?3",
    )?;
    let below = below.map_or(i64::MAX, i64::from);
    let mut rows = st.query(params![sid.as_str(), below, i64::from(limit.max(1))])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let key: String = r.get(0)?;
        let data: String = r.get(1)?;
        out.push((turn_from_data(&key, &data)?, r.get(2)?));
    }
    Ok(out)
}

fn snapshot(c: &Connection, sid: &SessionId, w: Window) -> Result<SnapshotData> {
    let session = rows::require_session(c, sid)?;
    let mut used = nonneg(byte_len(&to_json("session", &session)?));
    let open = collect_data(
        c,
        "SELECT id, data FROM request WHERE session_id = ?1 AND status = 'open' \
         ORDER BY created_ms, id",
        [sid.as_str()],
        request_from_data,
    )?;
    for r in &open {
        used += nonneg(byte_len(&to_json("request", r)?));
    }
    let turns = turns_desc(c, sid, None, w.turns)?;
    let walked = walk(c, turns, None, w.max_bytes, used, w.images, true)?;
    let mut requests = walked.requests;
    requests.extend(open);
    requests.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    Ok(SnapshotData {
        last_seq: session.last_seq,
        session,
        turns: walked.turns,
        items: walked.items,
        requests,
        has_older: walked.has_older,
        bytes: walked.used,
    })
}

fn page(c: &Connection, sid: &SessionId, cursor: &PageCursor, w: Window) -> Result<ItemsPage> {
    let (turns, bound) = match cursor {
        PageCursor::BeforeItem(iid) => {
            let row: Option<(i64, String, String)> = c
                .prepare_cached("SELECT pos, turn_id, session_id FROM item WHERE id = ?1")?
                .query_row([iid.as_str()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?;
            let (pos, tid, _) = row
                .filter(|(_, _, s)| s == sid.as_str())
                .ok_or_else(|| Error::not_found("item", iid))?;
            let tid: TurnId = crate::codec::id("item", iid.as_str(), &tid)?;
            let (turn, bytes) =
                rows::load_turn(c, &tid)?.ok_or_else(|| Error::not_found("turn", &tid))?;
            let mut turns = vec![(turn.clone(), bytes)];
            turns.extend(turns_desc(c, sid, Some(turn.index), w.turns.max(1))?);
            (turns, Some(pos))
        }
        PageCursor::BeforeTurn(tid) => {
            let (turn, _) = rows::load_turn(c, tid)?
                .filter(|(t, _)| t.session_id == *sid)
                .ok_or_else(|| Error::not_found("turn", tid))?;
            (turns_desc(c, sid, Some(turn.index), w.turns)?, None)
        }
    };
    // With `before_item` the cursor's own turn may be skipped (nothing older
    // in it), so one extra candidate turn was loaded; trim after the walk.
    let walked = walk(c, turns, bound, w.max_bytes, 0, w.images, false)?;
    let mut out = walked;
    let max = usize::try_from(w.turns.max(1)).unwrap_or(usize::MAX);
    if out.turns.len() > max {
        let drop = out.turns.len() - max;
        let dropped: Vec<TurnId> = out.turns.drain(..drop).map(|t| t.id).collect();
        out.items.retain(|i| !dropped.contains(&i.turn_id));
        out.requests
            .retain(|r| r.turn_id.as_ref().is_none_or(|t| !dropped.contains(t)));
        out.has_older = true;
        out.used = measure(&out.turns, &out.items, &out.requests)?;
    }
    Ok(ItemsPage {
        turns: out.turns,
        items: out.items,
        requests: out.requests,
        has_older: out.has_older,
        bytes: out.used,
    })
}

fn measure(turns: &[Turn], items: &[Item], requests: &[Request]) -> Result<u64> {
    let mut n = 0;
    for t in turns {
        n += nonneg(byte_len(&to_json("turn", t)?));
    }
    for i in items {
        n += nonneg(byte_len(&to_json("item", i)?));
    }
    for r in requests {
        n += nonneg(byte_len(&to_json("request", r)?));
    }
    Ok(n)
}

impl Store {
    /// The stored data for a `session/subscribe` snapshot: the session, its
    /// most recent `window.turns` turns, their completed items newest first
    /// as far as `window.max_bytes` allows (the oldest turn may be partial),
    /// their requests plus every open request, and `has_older`. All read in
    /// one transaction, so `last_seq` matches the data exactly.
    pub async fn snapshot(&self, session_id: SessionId, window: Window) -> Result<SnapshotData> {
        self.read(move |c| snapshot(c, &session_id, window)).await
    }

    /// A `session/items` page: the newest completed items older than the
    /// cursor, with their turns (at most `window.turns`) and requests, under
    /// the byte budget. At least one item is returned when any older item
    /// exists. Fails with [`Error::NotFound`] when the cursor's item or turn
    /// is not in this session.
    pub async fn items_page(
        &self,
        session_id: SessionId,
        cursor: PageCursor,
        window: Window,
    ) -> Result<ItemsPage> {
        self.read(move |c| page(c, &session_id, &cursor, window))
            .await
    }

    /// One item in full (any status, image data included), for
    /// `session/item`. [`Error::NotFound`] when it is not in this session.
    pub async fn session_item(&self, session_id: SessionId, item_id: ItemId) -> Result<Item> {
        self.read(move |c| {
            rows::load_item(c, &item_id)?
                .filter(|(_, s)| s == session_id.as_str())
                .map(|(i, _)| i)
                .ok_or_else(|| Error::not_found("item", &item_id))
        })
        .await
    }
}
