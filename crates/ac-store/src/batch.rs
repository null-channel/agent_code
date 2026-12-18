//! The write path: [`SessionBatch`] and [`Store::commit`].
//!
//! A session actor describes one logical change as a batch, then commits it.
//! The whole batch is one SQLite transaction: either every operation in it is
//! applied and every event in it gets a sequence number, or nothing is
//! written and no sequence number is used.

use ac_protocol::driver::{RateLimitInfo, ResumeToken};
use ac_protocol::events::{Durability, Event, EventPayload};
use ac_protocol::methods::usage::UsageRow;
use ac_protocol::model::{Item, Request, Session, SessionPatch, Turn};
use ac_protocol::{RequestId, SessionId, Timestamp, TurnId};
use rusqlite::{Transaction, params};

use crate::codec::{byte_len, int, to_json};
use crate::driver_ids;
use crate::error::{Error, Result};
use crate::handle::Store;
use crate::rows;
use crate::usage;

/// One logical change to one session, committed atomically by
/// [`Store::commit`].
///
/// Build it with the methods below, in the order the changes happened; they
/// are applied in that order inside one transaction. Building a batch does
/// not touch the database, so it is cheap and infallible; every check runs at
/// commit time, and a failed check rolls the whole batch back.
///
/// Durable events can only be stored through a batch, and their sequence
/// numbers are assigned by the store at commit time: there is no way to
/// choose one.
///
/// ```no_run
/// # async fn demo(store: ac_store::Store, item: ac_protocol::model::Item) -> ac_store::Result<()> {
/// use ac_protocol::events::{EventPayload, ItemCompletedData};
/// let session_id = ac_protocol::SessionId::parse("ses_1").unwrap();
/// let mut batch = ac_store::SessionBatch::new(session_id);
/// batch.put_item(item.clone());
/// batch.append_event(EventPayload::ItemCompleted(ItemCompletedData { item }));
/// let committed = store.commit(batch).await?;
/// for event in committed.events { /* publish, in order */ }
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
#[must_use = "a batch does nothing until it is passed to Store::commit"]
pub struct SessionBatch {
    session_id: SessionId,
    ops: Vec<Op>,
}

#[derive(Debug, Clone)]
enum Op {
    PutSession(Box<Session>),
    PatchSession(Box<SessionPatch>),
    RateLimit(Option<RateLimitInfo>),
    ResumeToken(Option<ResumeToken>),
    PutTurn(Box<Turn>),
    Rewound(Vec<TurnId>, Timestamp),
    PutItem(Box<Item>),
    PutRequest(Box<Request>),
    Event(Timestamp, Box<EventPayload>),
    Usage(Box<UsageRow>),
    DriverTurnId(TurnId, Option<String>),
    DriverRequestId(RequestId, Option<String>),
}

impl SessionBatch {
    /// An empty batch for an existing session.
    pub fn new(session_id: SessionId) -> Self {
        Self {
            session_id,
            ops: Vec::new(),
        }
    }

    /// A batch that creates `session` (or replaces its fields, if it exists).
    /// Further operations may follow, for example the turns and items copied
    /// into a fork. The session's project must exist.
    pub fn create(session: Session) -> Self {
        let mut b = Self::new(session.id.clone());
        b.put_session(session);
        b
    }

    /// The session this batch writes to.
    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    /// True when the batch has no operations. Committing it changes nothing.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Number of durable events the batch will append.
    pub fn event_count(&self) -> usize {
        self.ops
            .iter()
            .filter(|o| matches!(o, Op::Event(..)))
            .count()
    }

    /// Writes every field of the session row. `session.id` must be the
    /// batch's session. `last_seq` and `usage` are ignored: the store owns
    /// them (`usage` is always the total of the session's usage rows; see
    /// [`insert_usage`](Self::insert_usage)).
    pub fn put_session(&mut self, session: Session) -> &mut Self {
        self.ops.push(Op::PutSession(Box::new(session)));
        self
    }

    /// Applies a `session.updated` patch to the stored session, with exactly
    /// the semantics of [`Session::apply_patch`], except that `usage` is
    /// ignored (the store owns the totals). The patch is not an event: append
    /// a `session.updated` event as well if clients should see it.
    pub fn patch_session(&mut self, patch: SessionPatch) -> &mut Self {
        self.ops.push(Op::PatchSession(Box::new(patch)));
        self
    }

    /// Stores the latest rate-limit state (`None` clears it).
    pub fn set_rate_limit(&mut self, info: Option<RateLimitInfo>) -> &mut Self {
        self.ops.push(Op::RateLimit(info));
        self
    }

    /// Stores the driver's resume token (`None` clears it). Read it back with
    /// [`Store::resume_token`]. It is not part of [`Session`] and never sent
    /// to clients.
    pub fn set_resume_token(&mut self, token: Option<ResumeToken>) -> &mut Self {
        self.ops.push(Op::ResumeToken(token));
        self
    }

    /// Inserts or replaces a turn. Its `session_id` must be the batch's
    /// session and its `index` unique in the session.
    pub fn put_turn(&mut self, turn: Turn) -> &mut Self {
        self.ops.push(Op::PutTurn(Box::new(turn)));
        self
    }

    /// Sets `rewound_at` on stored turns of this session (the turns are kept).
    pub fn mark_turns_rewound(&mut self, turn_ids: Vec<TurnId>, at: Timestamp) -> &mut Self {
        self.ops.push(Op::Rewound(turn_ids, at));
        self
    }

    /// Inserts or replaces an item. Its turn must exist in this session
    /// (stored earlier, or put earlier in this batch). A new item takes the
    /// next position in the session's creation order; replacing an item keeps
    /// its position.
    pub fn put_item(&mut self, item: Item) -> &mut Self {
        self.ops.push(Op::PutItem(Box::new(item)));
        self
    }

    /// Inserts or replaces a request. Its `session_id` must be the batch's
    /// session; its turn, when set, must exist in this session.
    pub fn put_request(&mut self, request: Request) -> &mut Self {
        self.ops.push(Op::PutRequest(Box::new(request)));
        self
    }

    /// Appends a durable session event, timestamped now. The store assigns
    /// its `seq` at commit. An ephemeral or unknown event type fails the
    /// commit with [`Error::NotDurable`].
    pub fn append_event(&mut self, payload: EventPayload) -> &mut Self {
        self.append_event_at(Timestamp::now(), payload)
    }

    /// Like [`append_event`](Self::append_event) with an explicit timestamp.
    pub fn append_event_at(&mut self, ts: Timestamp, payload: EventPayload) -> &mut Self {
        self.ops.push(Op::Event(ts, Box::new(payload)));
        self
    }

    /// Inserts a usage row (metrics.md 1.3). Its `session_id` must be the
    /// batch's session. A row with purpose `turn` replaces an earlier `turn`
    /// row for the same turn; rows with other purposes (background calls) are
    /// always added. The session's `usage` totals are recomputed from its
    /// rows in the same transaction (with [`crate::UsageTotals`], which an
    /// actor can use to compute the same totals in memory, for example for a
    /// `session.updated` event in this batch).
    pub fn insert_usage(&mut self, row: UsageRow) -> &mut Self {
        self.ops.push(Op::Usage(Box::new(row)));
        self
    }

    /// Stores the driver's own id for a turn (`None` clears it). The turn
    /// must exist in this session (stored earlier, or put earlier in this
    /// batch). Read it back with [`Store::driver_ids`]; it is not part of
    /// [`Turn`] and never sent to clients. Replacing the turn with
    /// [`put_turn`](Self::put_turn) keeps it.
    pub fn set_driver_turn_id(
        &mut self,
        turn_id: TurnId,
        driver_turn_id: Option<String>,
    ) -> &mut Self {
        self.ops.push(Op::DriverTurnId(turn_id, driver_turn_id));
        self
    }

    /// Stores the driver's own id for a request (`None` clears it). The
    /// request must exist in this session (stored earlier, or put earlier in
    /// this batch). Read it back with [`Store::driver_ids`]; it is not part
    /// of [`Request`] and never sent to clients. Replacing the request with
    /// [`put_request`](Self::put_request) keeps it.
    pub fn set_driver_request_id(
        &mut self,
        request_id: RequestId,
        driver_request_id: Option<String>,
    ) -> &mut Self {
        self.ops
            .push(Op::DriverRequestId(request_id, driver_request_id));
        self
    }
}

/// What a committed batch produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Committed {
    /// The appended events, complete with `seq` (consecutive, starting at the
    /// previous `last_seq + 1`) and in the order they were added. Publish
    /// these, in this order.
    pub events: Vec<Event>,
    /// The session's `last_seq` after the commit.
    pub last_seq: u64,
    /// The session as stored after the commit (including recomputed usage
    /// totals and `last_seq`).
    pub session: Session,
}

impl Store {
    /// Commits a batch in one transaction and returns the sequenced events.
    ///
    /// Writes from all sessions are serialised on the store's single writer
    /// thread, so batches commit one at a time in the order `commit` was
    /// called. Sequence numbers are assigned inside the transaction from the
    /// session's stored `last_seq`, so they are gapless and increase by one
    /// per event however many actors commit at once. If any operation fails,
    /// nothing from the batch is stored, no sequence number is used and
    /// readers never see any part of it.
    pub async fn commit(&self, batch: SessionBatch) -> Result<Committed> {
        self.write(move |tx| apply(tx, batch)).await
    }
}

fn apply(tx: &Transaction<'_>, batch: SessionBatch) -> Result<Committed> {
    let sid = batch.session_id;
    let mut events: Vec<(Timestamp, EventPayload)> = Vec::new();
    let mut usage_changed = false;
    for op in batch.ops {
        match op {
            Op::PutSession(s) => {
                same_session("session", s.id.as_str(), &sid, s.id.as_str())?;
                rows::write_session(tx, &s)?;
                usage_changed = true;
            }
            Op::PatchSession(mut p) => {
                // Keep the stored total. Only a full session write or a usage
                // row in this batch needs a fresh rollup.
                p.usage = None;
                let mut s = rows::require_session(tx, &sid)?;
                s.apply_patch(&p);
                rows::write_session(tx, &s)?;
            }
            Op::RateLimit(r) => {
                let v = r.as_ref().map(|r| to_json("rate limit", r)).transpose()?;
                update_session_col(tx, &sid, "rate_limit", v)?;
            }
            Op::ResumeToken(t) => {
                update_session_col(tx, &sid, "resume_token", t.map(|t| t.0))?;
            }
            Op::PutTurn(t) => {
                same_session("turn", t.id.as_str(), &sid, t.session_id.as_str())?;
                if let Some(owner) = rows::turn_session(tx, &t.id)? {
                    same_session("turn", t.id.as_str(), &sid, &owner)?;
                }
                rows::write_turn(tx, &t)?;
            }
            Op::Rewound(ids, at) => {
                for tid in ids {
                    let (mut t, _) =
                        rows::load_turn(tx, &tid)?.ok_or_else(|| Error::not_found("turn", &tid))?;
                    same_session("turn", tid.as_str(), &sid, t.session_id.as_str())?;
                    t.rewound_at = Some(at);
                    rows::write_turn(tx, &t)?;
                }
            }
            Op::PutItem(it) => {
                let owner = rows::turn_session(tx, &it.turn_id)?
                    .ok_or_else(|| Error::not_found("turn", &it.turn_id))?;
                same_session("item", it.id.as_str(), &sid, &owner)?;
                if let Some((_, owner)) = rows::load_item(tx, &it.id)? {
                    same_session("item", it.id.as_str(), &sid, &owner)?;
                }
                rows::write_item(tx, &sid, &it)?;
            }
            Op::PutRequest(r) => {
                same_session("request", r.id.as_str(), &sid, r.session_id.as_str())?;
                if let Some(tid) = &r.turn_id {
                    let owner = rows::turn_session(tx, tid)?
                        .ok_or_else(|| Error::not_found("turn", tid))?;
                    same_session("request", r.id.as_str(), &sid, &owner)?;
                }
                if let Some(old) = rows::load_request(tx, &r.id)? {
                    same_session("request", r.id.as_str(), &sid, old.session_id.as_str())?;
                }
                rows::write_request(tx, &r)?;
            }
            Op::Event(ts, payload) => {
                if payload.durability() != Some(Durability::Durable) {
                    return Err(Error::NotDurable {
                        event_type: payload.tag().to_owned(),
                    });
                }
                events.push((ts, *payload));
            }
            Op::Usage(row) => {
                same_session(
                    "usage row",
                    row.session_id.as_str(),
                    &sid,
                    row.session_id.as_str(),
                )?;
                usage::insert_row(tx, &row)?;
                usage_changed = true;
            }
            Op::DriverTurnId(tid, driver_id) => {
                driver_ids::set_turn(tx, &sid, &tid, driver_id.as_deref())?;
            }
            Op::DriverRequestId(rid, driver_id) => {
                driver_ids::set_request(tx, &sid, &rid, driver_id.as_deref())?;
            }
        }
    }

    let session = rows::require_session(tx, &sid)?;
    let mut seq = session.last_seq;
    let mut out = Vec::with_capacity(events.len());
    if !events.is_empty() {
        let mut st = tx.prepare_cached(
            "INSERT INTO event (session_id, seq, ts_ms, type, bytes, data) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (ts, payload) in events {
            seq += 1;
            let event = Event::durable(sid.clone(), seq, ts, payload);
            let data = to_json("event", &event)?;
            st.execute(params![
                sid.as_str(),
                int("seq", seq)?,
                ts.unix_millis(),
                event.event_type(),
                byte_len(&data),
                data,
            ])?;
            out.push(event);
        }
        tx.prepare_cached("UPDATE session SET last_seq = ?2 WHERE id = ?1")?
            .execute(params![sid.as_str(), int("seq", seq)?])?;
    }
    // The session's usage is always the total of its rows, whatever a
    // put or patch in this batch said.
    if usage_changed {
        let totals = usage::session_totals(tx, &sid)?;
        tx.prepare_cached("UPDATE session SET usage = ?2 WHERE id = ?1")?
            .execute(params![sid.as_str(), to_json("usage", &totals)?])?;
    }
    let session = if out.is_empty() && !usage_changed {
        session
    } else {
        rows::require_session(tx, &sid)?
    };
    Ok(Committed {
        events: out,
        last_seq: seq,
        session,
    })
}

fn same_session(kind: &'static str, id: &str, expected: &SessionId, actual: &str) -> Result<()> {
    if expected.as_str() == actual {
        Ok(())
    } else {
        Err(Error::WrongSession {
            kind,
            id: id.to_owned(),
            expected: expected.to_string(),
            actual: actual.to_owned(),
        })
    }
}

fn update_session_col(
    tx: &Transaction<'_>,
    sid: &SessionId,
    col: &'static str,
    value: Option<String>,
) -> Result<()> {
    let sql = format!("UPDATE session SET {col} = ?2 WHERE id = ?1");
    let n = tx
        .prepare_cached(&sql)?
        .execute(params![sid.as_str(), value])?;
    if n == 0 {
        return Err(Error::not_found("session", sid));
    }
    Ok(())
}
