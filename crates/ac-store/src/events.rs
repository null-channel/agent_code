//! The durable event log: replay after a sequence number and pruning.
//!
//! Events are appended only by [`crate::SessionBatch`]. The log is a
//! retention window, not the truth: the session tables hold the result of
//! every event, so old events can be pruned. A reader asking for events the
//! store no longer has is told so ([`Replay::Pruned`]) and sends a snapshot.

use ac_protocol::events::Event;
use ac_protocol::{SessionId, Timestamp};
use rusqlite::{Connection, OptionalExtension, params};

use crate::codec::{from_json, int, uint};
use crate::error::{Error, Result};
use crate::handle::Store;

/// The answer to "events after `seq`".
#[derive(Debug, Clone, PartialEq)]
pub enum Replay {
    /// Every durable event after the cursor, in order (empty when the reader
    /// is up to date).
    Events {
        /// The events, `seq` consecutive from `after_seq + 1` to `last_seq`.
        events: Vec<Event>,
        /// The session's `last_seq`.
        last_seq: u64,
        /// Sum of the stored JSON sizes of `events`.
        bytes: u64,
    },
    /// Some events after the cursor were pruned: send a snapshot.
    Pruned {
        /// The session's `last_seq`.
        last_seq: u64,
    },
    /// The cursor is ahead of the session (for example after a reset): send
    /// a snapshot.
    Ahead {
        /// The session's `last_seq`.
        last_seq: u64,
    },
    /// The missing events exceed the byte budget: send a snapshot.
    TooLarge {
        /// The session's `last_seq`.
        last_seq: u64,
    },
}

impl Replay {
    /// The session's `last_seq`, whatever the outcome.
    pub fn last_seq(&self) -> u64 {
        match self {
            Self::Events { last_seq, .. }
            | Self::Pruned { last_seq }
            | Self::Ahead { last_seq }
            | Self::TooLarge { last_seq } => *last_seq,
        }
    }
}

/// What [`Store::prune_events`] keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventRetention {
    /// Events with a timestamp before this may be deleted.
    pub before: Timestamp,
    /// The newest this-many events of every session are always kept,
    /// whatever their age.
    pub keep_latest: u64,
}

fn replay(c: &Connection, sid: &SessionId, after: u64, max_bytes: u64) -> Result<Replay> {
    let row: Option<(i64, i64)> = c
        .prepare_cached("SELECT last_seq, pruned_seq FROM session WHERE id = ?1")?
        .query_row([sid.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let (last, pruned) = row.ok_or_else(|| Error::not_found("session", sid))?;
    let last_seq = uint("session", sid.as_str(), last)?;
    let pruned = uint("session", sid.as_str(), pruned)?;
    if after > last_seq {
        return Ok(Replay::Ahead { last_seq });
    }
    if after < pruned {
        return Ok(Replay::Pruned { last_seq });
    }
    let total: i64 = c
        .prepare_cached(
            "SELECT COALESCE(SUM(bytes), 0) FROM event WHERE session_id = ?1 AND seq > ?2",
        )?
        .query_row(params![sid.as_str(), int("seq", after)?], |r| r.get(0))?;
    let bytes = u64::try_from(total).unwrap_or(0);
    if bytes > max_bytes {
        return Ok(Replay::TooLarge { last_seq });
    }
    let mut st = c.prepare_cached(
        "SELECT seq, data FROM event WHERE session_id = ?1 AND seq > ?2 ORDER BY seq",
    )?;
    let mut rows = st.query(params![sid.as_str(), int("seq", after)?])?;
    let mut events = Vec::new();
    let mut expect = after + 1;
    while let Some(r) = rows.next()? {
        let seq = uint("event", sid.as_str(), r.get(0)?)?;
        let key = format!("{sid}/{seq}");
        if seq != expect {
            return Err(Error::corrupt(
                "event",
                key,
                format!("expected seq {expect}"),
            ));
        }
        let data: String = r.get(1)?;
        events.push(from_json::<Event>("event", &key, &data)?);
        expect += 1;
    }
    if expect != last_seq + 1 {
        // The log ends early: treat the missing tail like pruned events.
        return Ok(Replay::Pruned { last_seq });
    }
    Ok(Replay::Events {
        events,
        last_seq,
        bytes,
    })
}

fn prune(c: &Connection, r: EventRetention) -> Result<u64> {
    // Per session: the highest seq that may go is the smaller of "older than
    // `before`" and "not among the newest `keep_latest`".
    let mut st = c.prepare(
        "SELECT s.id, s.last_seq, \
         (SELECT MAX(e.seq) FROM event e WHERE e.session_id = s.id AND e.ts_ms < ?1) \
         FROM session s",
    )?;
    let mut rows = st.query([r.before.unix_millis()])?;
    let mut plan: Vec<(String, i64)> = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let last: i64 = row.get(1)?;
        let Some(old): Option<i64> = row.get(2)? else {
            continue;
        };
        let keep_floor = last.saturating_sub(int("keep_latest", r.keep_latest)?);
        let upto = old.min(keep_floor);
        if upto > 0 {
            plan.push((id, upto));
        }
    }
    drop(rows);
    let mut deleted = 0u64;
    for (id, upto) in plan {
        let n = c
            .prepare_cached("DELETE FROM event WHERE session_id = ?1 AND seq <= ?2")?
            .execute(params![id, upto])?;
        c.prepare_cached("UPDATE session SET pruned_seq = MAX(pruned_seq, ?2) WHERE id = ?1")?
            .execute(params![id, upto])?;
        deleted += n as u64;
    }
    Ok(deleted)
}

impl Store {
    /// Durable events of a session with `seq > after_seq`, or why they
    /// cannot be replayed. `max_bytes` bounds the stored JSON size of the
    /// events; beyond it the answer is [`Replay::TooLarge`]. All in one read
    /// transaction, so a [`Replay::Events`] answer is complete up to its
    /// `last_seq`. [`Error::NotFound`] when the session does not exist.
    pub async fn events_after(
        &self,
        session_id: SessionId,
        after_seq: u64,
        max_bytes: u64,
    ) -> Result<Replay> {
        self.read(move |c| replay(c, &session_id, after_seq, max_bytes))
            .await
    }

    /// Deletes old events (see [`EventRetention`]) and returns how many were
    /// deleted. Readers asking for pruned events get [`Replay::Pruned`]. The
    /// server schedules this; nothing prunes automatically.
    pub async fn prune_events(&self, retention: EventRetention) -> Result<u64> {
        self.write(move |c| prune(c, retention)).await
    }
}
