//! Normalisation: rewrites what is random or wall-clock in real life to
//! stable values, consistently across one transcript.
//!
//! - Identifiers (`prj_`, `ses_`, `trn_`, `itm_`, `req_`, `tok_`, `srv_`
//!   followed by a UUIDv7) become the prefix and a four-digit counter per
//!   prefix, in order of first appearance: `ses_0001`, `itm_0003`. They are
//!   rewritten wherever they appear, inside longer strings and object keys
//!   too. Token secrets (`act_` and 64 hex digits) become `act_0001`, ...
//! - Timestamps (the event `ts` and every field ending in `_at`) become
//!   `2026-01-01T00:00:00.000Z` plus one second per distinct *slot*, in
//!   order of first appearance. A slot is what the timestamp means, not its
//!   raw value, so two values that happen to fall in the same millisecond
//!   never merge differently from run to run:
//!   - an event's `ts`: the session and `seq` for a durable event (a
//!     replayed event keeps the time it had live); every ephemeral or
//!     server event gets its own;
//!   - `updated_at` of a session, a session summary or a session patch: one
//!     value per session, pinned;
//!   - `rewound_at`: one per revert (the raw value);
//!   - any other `*_at` field of an object with a prefixed `id`: that id
//!     and the field name;
//!   - anything else: its own value at each occurrence.
//!
//! Object keys are visited in sorted order so the result does not depend
//! on how `serde_json` orders keys.

use std::collections::HashMap;

use ac_protocol::Timestamp;
use serde_json::{Map, Value};

use crate::format::{Direction, Record};

/// Identifier prefixes rewritten, without the underscore.
const ID_PREFIXES: &[&str] = &["prj", "ses", "trn", "itm", "req", "tok", "srv"];
/// Hex digits in a generated identifier body (a UUID without dashes).
const ID_BODY: usize = 32;
/// The token secret prefix and the hex digits after it.
const SECRET_PREFIX: &str = "act";
const SECRET_BODY: usize = 64;
/// The first normalised timestamp: 2026-01-01T00:00:00.000Z.
pub const BASE_UNIX_MILLIS: i64 = 1_767_225_600_000;

/// The state of one transcript's normalisation.
#[derive(Debug, Default)]
pub struct Normalizer {
    ids: HashMap<String, String>,
    counters: HashMap<String, usize>,
    slots: HashMap<String, Value>,
    unique: usize,
}

/// The order an object's keys are visited in, so slots first seen in one
/// message are numbered in the order things happen: a session before its
/// turns, a turn before its items, items before requests, an object's
/// start time before its nested values, and its end times and an event's
/// `ts` last. Ties go by key name.
fn visit_rank(key: &str) -> u8 {
    match key {
        "created_at" => 0,
        "started_at" => 1,
        "updated_at" => 2,
        "session" => 3,
        "turn" | "turns" => 4,
        "item" | "items" => 5,
        "in_flight" => 6,
        "request" | "requests" => 7,
        "events" => 8,
        "completed_at" => 10,
        "resolved_at" => 11,
        "rewound_at" => 12,
        "ts" => 13,
        _ => 9,
    }
}

fn is_hex(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

impl Normalizer {
    /// A fresh normaliser.
    pub fn new() -> Self {
        Self::default()
    }

    fn id_for(&mut self, prefix: &str, raw: &str) -> String {
        if let Some(n) = self.ids.get(raw) {
            return n.clone();
        }
        let c = self.counters.entry(prefix.to_owned()).or_insert(0);
        *c += 1;
        let n = format!("{prefix}_{:04}", *c);
        self.ids.insert(raw.to_owned(), n.clone());
        n
    }

    /// Rewrites every generated identifier and token secret in a string.
    pub fn rewrite_ids(&mut self, s: &str) -> String {
        let bytes = s.as_bytes();
        let mut out = String::with_capacity(s.len());
        let mut i = 0;
        let mut copied = 0;
        while i < bytes.len() {
            if i > 0 && is_word(bytes[i - 1]) {
                i += 1;
                continue;
            }
            let found = ID_PREFIXES
                .iter()
                .map(|p| (*p, ID_BODY))
                .chain(std::iter::once((SECRET_PREFIX, SECRET_BODY)))
                .find_map(|(p, body)| {
                    let start = i + p.len() + 1;
                    let end = start + body;
                    let ok = bytes.len() >= end
                        && s.is_char_boundary(i)
                        && bytes[i..].starts_with(p.as_bytes())
                        && bytes[i + p.len()] == b'_'
                        && bytes[start..end].iter().all(|b| is_hex(*b))
                        && (end == bytes.len() || !is_word(bytes[end]));
                    ok.then_some((p, end))
                });
            match found {
                Some((p, end)) => {
                    out.push_str(&s[copied..i]);
                    let id = self.id_for(p, &s[i..end]);
                    out.push_str(&id);
                    i = end;
                    copied = end;
                }
                None => i += 1,
            }
        }
        out.push_str(&s[copied..]);
        out
    }

    /// Normalises one message (or any JSON value) in place: identifiers
    /// first, then timestamps.
    pub fn message(&mut self, v: &mut Value) {
        self.ids_in(v);
        self.times_in(v, None);
    }

    fn ids_in(&mut self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.rewrite_ids(s),
            Value::Array(a) => a.iter_mut().for_each(|x| self.ids_in(x)),
            Value::Object(m) => {
                let mut keys: Vec<String> = m.keys().cloned().collect();
                keys.sort();
                let mut out = Map::new();
                for k in keys {
                    if let Some(mut x) = m.remove(&k) {
                        self.ids_in(&mut x);
                        out.insert(self.rewrite_ids(&k), x);
                    }
                }
                *m = out;
            }
            _ => {}
        }
    }

    fn slot_value(&mut self, slot: String) -> Value {
        let n = self.slots.len() as i64;
        self.slots
            .entry(slot)
            .or_insert_with(|| {
                let ts = Timestamp::from_unix_millis(BASE_UNIX_MILLIS + n * 1000);
                ts.and_then(|t| serde_json::to_value(t).ok())
                    .unwrap_or(Value::Null)
            })
            .clone()
    }

    fn unique_slot(&mut self) -> String {
        self.unique += 1;
        format!("occ|{}", self.unique)
    }

    fn times_in(&mut self, v: &mut Value, session: Option<&str>) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(|x| self.times_in(x, session)),
            Value::Object(m) => {
                let owner = m
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| {
                        ID_PREFIXES
                            .iter()
                            .any(|p| id.strip_prefix(p).is_some_and(|r| r.starts_with('_')))
                    })
                    .map(str::to_owned);
                let own_session = owner
                    .clone()
                    .filter(|id| id.starts_with("ses_"))
                    .or_else(|| {
                        m.get("session_id")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .or_else(|| session.map(str::to_owned));
                let seq = m.get("seq").and_then(Value::as_u64);
                let mut keys: Vec<String> = m.keys().cloned().collect();
                keys.sort_by(|a, b| (visit_rank(a), a).cmp(&(visit_rank(b), b)));
                for k in keys {
                    let Some(x) = m.get_mut(&k) else { continue };
                    let is_time = (k == "ts" || k.ends_with("_at"))
                        && x.as_str().is_some_and(|s| Timestamp::parse(s).is_ok());
                    if !is_time {
                        self.times_in(x, own_session.as_deref());
                        continue;
                    }
                    let raw = x.as_str().unwrap_or_default().to_owned();
                    let slot = match (k.as_str(), &own_session, seq, &owner) {
                        ("ts", Some(s), Some(q), _) => format!("ev|{s}|{q}"),
                        ("ts", ..) => self.unique_slot(),
                        ("updated_at", Some(s), ..) => format!("updated|{s}"),
                        ("rewound_at", ..) => format!("rewound|{raw}"),
                        (_, _, _, Some(o)) => format!("{o}|{k}"),
                        _ => self.unique_slot(),
                    };
                    *x = self.slot_value(slot);
                }
            }
            _ => {}
        }
    }
}

/// Puts each `turn/interrupt` response directly after its request.
///
/// The session's actor answers an interrupt before it publishes the events
/// the interrupt causes (the cancelled items, `turn.completed`), but the
/// answer is queued for the client by another task, so on a busy machine
/// those events occasionally overtake it. The recorder sends every request
/// when the server is idle, so whatever lies between an interrupt request
/// and its response was published after the answer: moving the response
/// up restores the order in which the server produced them.
pub fn interrupt_answers_first(mut records: Vec<Record>) -> Vec<Record> {
    let mut i = 0;
    while i < records.len() {
        let Some((client, conn, id)) = interrupt_request(&records[i]) else {
            i += 1;
            continue;
        };
        let answer = records
            .iter()
            .enumerate()
            .skip(i + 1)
            .find_map(|(j, r)| match r {
                Record::Message(m)
                    if m.client == client
                        && m.conn == conn
                        && m.dir == Direction::ToClient
                        && m.message.get("method").is_none()
                        && m.message.get("id") == Some(&id) =>
                {
                    Some(j)
                }
                _ => None,
            });
        if let Some(j) = answer
            && j > i + 1
        {
            let r = records.remove(j);
            records.insert(i + 1, r);
        }
        i += 1;
    }
    records
}

fn interrupt_request(r: &Record) -> Option<(String, u32, Value)> {
    let Record::Message(m) = r else { return None };
    let is_interrupt = m.dir == Direction::ToServer
        && m.message.get("method").and_then(Value::as_str) == Some("turn/interrupt");
    let id = m.message.get("id")?.clone();
    is_interrupt.then(|| (m.client.clone(), m.conn, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "ses_0193a1b2c3d4e5f60718293a4b5c6d7e";
    const B: &str = "itm_0193a1b2c3d4e5f60718293a4b5c6d7f";

    #[test]
    fn ids_get_stable_names_in_order_of_first_appearance() {
        let mut n = Normalizer::new();
        let mut v = json!({"b": format!("unknown item {B}"), "a": A, "c": {B: A}});
        n.message(&mut v);
        assert_eq!(
            v,
            json!({"a": "ses_0001", "b": "unknown item itm_0001", "c": {"itm_0001": "ses_0001"}})
        );
        // Not an id: too short, or part of a longer word.
        assert_eq!(
            n.rewrite_ids("ses_123 xses_0193a1b2c3d4e5f60718293a4b5c6d7e"),
            "ses_123 xses_0193a1b2c3d4e5f60718293a4b5c6d7e"
        );
        let secret = format!("act_{}", "ab".repeat(32));
        assert_eq!(n.rewrite_ids(&secret), "act_0001");
    }

    #[test]
    fn timestamps_follow_slots_not_values() {
        let mut n = Normalizer::new();
        let t = "2026-12-03T10:00:00.123Z";
        let mut v = json!([
            {"scope": "session", "session_id": "ses_1", "seq": 1, "ts": t,
             "data": {"turn": {"id": "trn_1", "started_at": t}}},
            {"scope": "session", "session_id": "ses_1", "ts": t},
            {"scope": "session", "session_id": "ses_1", "seq": 1, "ts": "2026-12-03T10:00:09.000Z"},
            {"id": "ses_1", "updated_at": t, "created_at": t}
        ]);
        n.message(&mut v);
        let base = "2026-01-01T00:00:0";
        assert_eq!(v[0]["data"]["turn"]["started_at"], format!("{base}0.000Z"));
        assert_eq!(v[0]["ts"], format!("{base}1.000Z"));
        assert_eq!(v[1]["ts"], format!("{base}2.000Z"));
        assert_eq!(v[2]["ts"], v[0]["ts"]);
        assert_eq!(v[3]["created_at"], format!("{base}3.000Z"));
        assert_eq!(v[3]["updated_at"], format!("{base}4.000Z"));
    }

    fn msg(dir: Direction, message: Value) -> Record {
        Record::Message(crate::format::MessageRecord {
            dir,
            client: "a".into(),
            conn: 1,
            t: 0,
            message,
        })
    }

    #[test]
    fn interrupt_answers_move_up_to_their_request() {
        let ev = msg(
            Direction::ToClient,
            json!({"method": "event", "params": {}}),
        );
        let records = vec![
            msg(
                Direction::ToServer,
                json!({"id": 5, "method": "turn/interrupt"}),
            ),
            ev.clone(),
            ev.clone(),
            msg(Direction::ToClient, json!({"id": 5, "result": {}})),
            ev.clone(),
        ];
        let out = interrupt_answers_first(records.clone());
        assert_eq!(out[1], records[3]);
        assert_eq!(out[2], ev);
        assert_eq!(out.len(), 5);
        // Other responses stay where they are.
        let mut other = records;
        if let Record::Message(m) = &mut other[0] {
            m.message["method"] = json!("turn/start");
        }
        assert_eq!(interrupt_answers_first(other.clone()), other);
    }
}
