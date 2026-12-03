//! Property-style check of the session mirror: for generated event
//! sequences, a snapshot taken at any point followed by the remaining events
//! gives the same view as applying every event from the start, and a replay
//! from any point gives the same view as a snapshot at the end.
//!
//! The generator plays the server: it keeps the authoritative session state,
//! changes it, and emits the events a server would, so it can produce the
//! snapshot at any point.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_client::SessionMirror;
use ac_protocol::SessionId;
use ac_protocol::events::Event;
use ac_protocol::model::{Item, Request, Session, Turn};
use ac_protocol::sync::{SessionReplay, SessionSnapshot};
use common::*;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

/// A small deterministic generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

/// The fake server's state and the events it has sent.
struct Server {
    sid: SessionId,
    session: Session,
    turns: Vec<Turn>,
    items: Vec<Item>,
    requests: Vec<Request>,
    seq: u64,
    clock: i64,
    next_id: u64,
    events: Vec<Event>,
    /// `snapshots[k]` is the state after the first `k` events.
    snapshots: Vec<SessionSnapshot>,
}

impl Server {
    fn new(sid: SessionId) -> Self {
        let session = session(&sid);
        let mut s = Self {
            sid,
            session,
            turns: Vec::new(),
            items: Vec::new(),
            requests: Vec::new(),
            seq: 0,
            clock: 0,
            next_id: 0,
            events: Vec::new(),
            snapshots: Vec::new(),
        };
        s.snapshots.push(s.snapshot());
        s
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{:04}", self.next_id)
    }

    fn tick(&mut self) -> i64 {
        self.clock += 1;
        self.clock
    }

    fn snapshot(&self) -> SessionSnapshot {
        let mut session = self.session.clone();
        session.last_seq = self.seq;
        SessionSnapshot {
            session,
            turns: self.turns.clone(),
            items: self
                .items
                .iter()
                .filter(|i| i.status.is_final())
                .cloned()
                .collect(),
            requests: self.requests.clone(),
            in_flight: self.in_flight(),
            last_seq: self.seq,
            has_older: false,
        }
    }

    fn in_flight(&self) -> Vec<Item> {
        self.items
            .iter()
            .filter(|i| !i.status.is_final())
            .cloned()
            .collect()
    }

    fn emit(&mut self, durable: bool, kind: &str, data: Value) {
        let seq = durable.then(|| {
            self.seq += 1;
            self.seq
        });
        self.session.last_seq = self.seq;
        self.events.push(ev(&self.sid, seq, kind, data));
        self.snapshots.push(self.snapshot());
    }

    fn set_turn(&mut self, t: Turn) {
        match self.turns.iter_mut().find(|x| x.id == t.id) {
            Some(x) => *x = t,
            None => self.turns.push(t),
        }
    }

    fn set_item(&mut self, i: Item) {
        match self.items.iter_mut().find(|x| x.id == i.id) {
            Some(x) => *x = i,
            None => self.items.push(i),
        }
    }

    fn set_request(&mut self, r: Request) {
        match self.requests.iter_mut().find(|x| x.id == r.id) {
            Some(x) => *x = r,
            None => self.requests.push(r),
        }
    }

    fn session_status(&mut self, status: &str) {
        self.session
            .apply_patch(&serde_json::from_value(json!({"status": status})).unwrap());
        self.emit(true, "session.updated", json!({"status": status}));
    }

    fn start_item(&mut self, rng: &mut Rng, turn: &str) -> String {
        let id = self.id("itm_");
        let at = self.tick();
        let item = if rng.chance(20) {
            unknown_item(&id, turn, "in_progress", at)
        } else {
            message(&id, turn, "", "in_progress", at)
        };
        self.set_item(item.clone());
        self.emit(true, "item.started", json!({"item": item}));
        id
    }

    fn stream_item(&mut self, rng: &mut Rng, id: &str) {
        let pos = self.items.iter().position(|i| i.id.as_str() == id).unwrap();
        for _ in 0..rng.below(4) {
            let text = format!("w{} ", rng.below(100));
            let item = &mut self.items[pos];
            let channel = serde_json::from_value(json!("text")).unwrap();
            if item.apply_delta(&channel, &text) {
                self.emit(
                    false,
                    "item.delta",
                    json!({"item_id": id, "channel": "text", "text": text}),
                );
            }
        }
        if rng.chance(30) && self.items[pos].body.is_known() {
            let body =
                json!({"kind": "agent_message", "text": format!("rewritten {}", rng.below(9))});
            let patch = serde_json::from_value(json!({"body": body})).unwrap();
            self.items[pos].apply_patch(&patch);
            self.emit(
                false,
                "item.updated",
                json!({"item_id": id, "patch": {"body": body}}),
            );
        }
    }

    fn complete_item(&mut self, id: &str) {
        let pos = self.items.iter().position(|i| i.id.as_str() == id).unwrap();
        let at = self.tick();
        let item = &mut self.items[pos];
        let mut v = serde_json::to_value(&*item).unwrap();
        v["status"] = json!("completed");
        v["completed_at"] = json!(ts(at));
        *item = serde_json::from_value(v).unwrap();
        let item = item.clone();
        self.emit(true, "item.completed", json!({"item": item}));
    }

    fn noise(&mut self, rng: &mut Rng) {
        if rng.chance(15) {
            self.emit(true, "turn.teleported", json!({"where": "elsewhere"}));
        }
        if rng.chance(15) {
            self.emit(false, "aura.shimmer", json!({}));
        }
    }

    /// One turn. `finish` false leaves it running with items in flight.
    fn turn(&mut self, rng: &mut Rng, index: u32, finish: bool) {
        let tid = self.id("trn_");
        let t = turn(&self.sid, &tid, index, "running");
        self.set_turn(t.clone());
        self.emit(true, "turn.started", json!({"turn": t}));
        self.session_status("running");
        let mut open: Vec<String> = Vec::new();
        for _ in 0..1 + rng.below(4) {
            open.push(self.start_item(rng, &tid));
            let pick = rng.below(open.len() as u64) as usize;
            let id = open[pick].clone();
            self.stream_item(rng, &id);
            self.noise(rng);
            if rng.chance(25) {
                let rid = self.id("req_");
                let r = permission(&rid, &self.sid, &tid, "open");
                self.set_request(r.clone());
                self.emit(true, "request.opened", json!({"request": r}));
                let r = permission(&rid, &self.sid, &tid, "resolved");
                self.set_request(r.clone());
                self.emit(true, "request.resolved", json!({"request": r}));
            }
            if finish && rng.chance(50) {
                let id = open.remove(rng.below(open.len() as u64) as usize);
                self.complete_item(&id);
            }
        }
        if !finish {
            return;
        }
        let usage = json!({"tool_calls": rng.below(10)});
        let pos = self.turns.len() - 1;
        self.turns[pos].usage = serde_json::from_value(usage.clone()).unwrap();
        self.emit(
            false,
            "usage.updated",
            json!({"turn_id": tid, "usage": usage}),
        );
        for id in std::mem::take(&mut open) {
            self.complete_item(&id);
        }
        let mut t = self.turns[pos].clone();
        t.checkpoint = Some(serde_json::from_value(json!({"after": format!("c{index}")})).unwrap());
        self.turns[pos].checkpoint = t.checkpoint.clone();
        self.emit(
            true,
            "checkpoint.created",
            json!({"turn_id": tid, "position": "after", "checkpoint": format!("c{index}")}),
        );
        let mut v = serde_json::to_value(&t).unwrap();
        v["status"] = json!("completed");
        v["stop_reason"] = json!("end_turn");
        v["completed_at"] = json!(ts(self.tick()));
        let t: Turn = serde_json::from_value(v).unwrap();
        self.set_turn(t.clone());
        self.emit(true, "turn.completed", json!({"turn": t}));
        self.session_status("idle");
        // Sometimes the agent emits an item after the turn ended.
        if rng.chance(30) {
            let id = self.start_item(rng, &tid);
            self.stream_item(rng, &id);
            self.complete_item(&id);
        }
        if rng.chance(20) {
            let at = ts(self.tick());
            let rewound: Vec<String> = self
                .turns
                .iter()
                .rev()
                .take(1 + rng.below(2) as usize)
                .map(|t| t.id.to_string())
                .collect();
            for t in self
                .turns
                .iter_mut()
                .filter(|t| rewound.contains(&t.id.to_string()))
            {
                t.rewound_at = Some(serde_json::from_value(json!(at)).unwrap());
            }
            self.emit(
                true,
                "turns.rewound",
                json!({"turn_ids": rewound, "rewound_at": at}),
            );
        }
    }
}

fn scenario(seed: u64) -> Server {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut s = Server::new(sid());
    let turns = 2 + rng.below(4) as u32;
    for i in 0..turns {
        let finish = i + 1 < turns || rng.chance(50);
        s.turn(&mut rng, i, finish);
    }
    s
}

fn from_snapshot(sid: &SessionId, snap: &SessionSnapshot) -> SessionMirror {
    let mut m = SessionMirror::new(sid.clone());
    m.apply_snapshot(snap);
    m
}

#[test]
fn a_snapshot_at_any_point_then_the_rest_equals_everything_from_the_start() {
    for seed in 0..64 {
        let s = scenario(seed);
        let n = s.events.len();
        let mut from_start = from_snapshot(&s.sid, &s.snapshots[0]);
        for e in &s.events {
            from_start.apply_event(e);
        }
        // The model and the mirror agree on the end state.
        let at_end = from_snapshot(&s.sid, &s.snapshots[n]);
        assert_eq!(from_start, at_end, "seed {seed}: events vs final snapshot");
        for k in 0..=n {
            let mut m = from_snapshot(&s.sid, &s.snapshots[k]);
            for e in &s.events[k..] {
                m.apply_event(e);
            }
            assert_eq!(m, from_start, "seed {seed}: snapshot at {k} of {n}");
        }
    }
}

#[test]
fn a_replay_from_any_point_equals_a_snapshot_at_the_end() {
    for seed in 0..64 {
        let s = scenario(seed);
        let n = s.events.len();
        let at_end = from_snapshot(&s.sid, &s.snapshots[n]);
        for k in 0..=n {
            let mut m = from_snapshot(&s.sid, &s.snapshots[k]);
            let replay = SessionReplay {
                events: s.events[k..]
                    .iter()
                    .filter(|e| e.seq.is_some())
                    .cloned()
                    .collect(),
                in_flight: s.in_flight(),
                last_seq: s.seq,
            };
            m.apply_replay(&replay);
            // Live usage of a running turn is ephemeral and not replayed;
            // the generator only sends it for turns that then complete.
            assert_eq!(m, at_end, "seed {seed}: replay after {k} of {n}");
        }
    }
}

#[test]
fn the_generator_covers_the_interesting_cases() {
    let mut kinds = std::collections::BTreeSet::new();
    let mut unknown_items = 0;
    let mut late_items = 0;
    for seed in 0..64 {
        let s = scenario(seed);
        for e in &s.events {
            kinds.insert(e.event_type().to_owned());
        }
        unknown_items += s.items.iter().filter(|i| !i.body.is_known()).count();
        late_items += s
            .items
            .iter()
            .filter(|i| {
                s.turns
                    .iter()
                    .find(|t| t.id == i.turn_id)
                    .and_then(|t| t.completed_at)
                    .is_some_and(|done| i.created_at > done)
            })
            .count();
    }
    for k in [
        "turn.started",
        "turn.completed",
        "turns.rewound",
        "item.started",
        "item.delta",
        "item.updated",
        "item.completed",
        "request.opened",
        "request.resolved",
        "usage.updated",
        "checkpoint.created",
        "session.updated",
        "turn.teleported",
        "aura.shimmer",
    ] {
        assert!(kinds.contains(k), "never generated {k}");
    }
    assert!(unknown_items > 0);
    assert!(late_items > 0);
}
