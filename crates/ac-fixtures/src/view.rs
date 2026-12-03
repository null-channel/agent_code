//! Expected views: what a client's reducer must hold after applying a
//! transcript's server messages, computed with `ac-client`'s
//! [`SessionMirror`].
//!
//! For every client and every session it subscribed to, the view file
//! holds the final view and one view per checkpoint mark of that client.

use std::collections::{BTreeMap, HashMap};

use ac_client::{SessionMirror, SyncState};
use ac_protocol::SessionId;
use ac_protocol::events::{EVENT_METHOD, Event};
use ac_protocol::model::Item;
use ac_protocol::sync::{SessionItemsResult, SessionSubscribeResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::canon;
use crate::format::{Direction, MarkKind, Record, Transcript};

/// The view file of one scenario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewFile {
    /// The scenario name.
    pub scenario: String,
    /// One entry per client and subscribed session, in order of first
    /// subscribe.
    pub views: Vec<ClientView>,
}

/// The views of one session as one client holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientView {
    /// The client's label.
    pub client: String,
    /// The session.
    pub session_id: String,
    /// The view after the client's last message.
    #[serde(rename = "final")]
    pub final_view: Value,
    /// Views at this client's checkpoint marks, by mark name.
    pub checkpoints: BTreeMap<String, Value>,
}

impl ViewFile {
    /// Pretty canonical JSON (sorted keys).
    pub fn to_json(&self) -> String {
        canon::pretty(&serde_json::to_value(self).unwrap_or(Value::Null))
    }
}

fn to_json<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn sync_json(s: &SyncState) -> Value {
    match s {
        SyncState::Empty => json!("empty"),
        SyncState::Synced => json!("synced"),
        SyncState::Lost => json!("lost"),
        SyncState::Gap { expected, got } => json!({"gap": {"expected": expected, "got": got}}),
    }
}

/// The view of one mirror as JSON.
pub fn mirror_view(m: &SessionMirror) -> Value {
    let turns: Vec<Value> = m
        .turns()
        .iter()
        .map(|t| json!({"turn": to_json(t), "items": m.items(&t.id).map(to_json).collect::<Vec<_>>()}))
        .collect();
    // Items whose turn is not held, grouped by turn in a stable order.
    let mut orphans: BTreeMap<String, Vec<&Item>> = BTreeMap::new();
    for item in m.all_items() {
        if m.turn(&item.turn_id).is_none() {
            orphans
                .entry(item.turn_id.to_string())
                .or_default()
                .push(item);
        }
    }
    let orphans: Vec<Value> = orphans.values().flatten().map(|i| to_json(*i)).collect();
    let open: Vec<Value> = m.open_requests().map(|r| json!(r.id)).collect();
    json!({
        "session_id": m.session_id(),
        "sync": sync_json(m.sync_state()),
        "last_seq": m.last_seq(),
        "has_older": m.has_older(),
        "status": m.status().map(to_json),
        "usage": m.usage().map(to_json),
        "session": m.session().map(to_json),
        "turns": turns,
        "orphan_items": orphans,
        "requests": m.requests().iter().map(to_json).collect::<Vec<_>>(),
        "open_requests": open,
    })
}

struct Mirrors {
    /// (client, session) in order of first subscribe.
    order: Vec<(String, String)>,
    mirrors: HashMap<(String, String), SessionMirror>,
    checkpoints: HashMap<(String, String), BTreeMap<String, Value>>,
}

impl Mirrors {
    fn get_or_add(&mut self, client: &str, sid: &str) -> Option<&mut SessionMirror> {
        let key = (client.to_owned(), sid.to_owned());
        if !self.mirrors.contains_key(&key) {
            let id = SessionId::parse(sid).ok()?;
            self.order.push(key.clone());
            self.mirrors.insert(key.clone(), SessionMirror::new(id));
        }
        self.mirrors.get_mut(&key)
    }

    fn of_client(&mut self, client: &str) -> impl Iterator<Item = &mut SessionMirror> {
        self.mirrors
            .iter_mut()
            .filter(move |((c, _), _)| c == client)
            .map(|(_, m)| m)
    }
}

/// A request a client sent and has not had answered.
struct Pending {
    method: String,
    session_id: Option<String>,
}

/// Applies a transcript's server messages to one mirror per client and
/// session, and returns the views.
pub fn views(t: &Transcript) -> ViewFile {
    let mut ms = Mirrors {
        order: Vec::new(),
        mirrors: HashMap::new(),
        checkpoints: HashMap::new(),
    };
    let mut pending: HashMap<(String, u32, String), Pending> = HashMap::new();
    for r in &t.records {
        match r {
            Record::Message(m) if m.dir == Direction::ToServer => {
                let msg = &m.message;
                let (Some(id), Some(method)) =
                    (msg.get("id"), msg.get("method").and_then(Value::as_str))
                else {
                    continue;
                };
                let sid = msg
                    .get("params")
                    .and_then(|p| p.get("session_id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                pending.insert(
                    (m.client.clone(), m.conn, id.to_string()),
                    Pending {
                        method: method.to_owned(),
                        session_id: sid,
                    },
                );
            }
            Record::Message(m) => {
                let msg = &m.message;
                if msg.get("method").and_then(Value::as_str) == Some(EVENT_METHOD) {
                    let params = msg.get("params").cloned().unwrap_or(Value::Null);
                    match serde_json::from_value::<Event>(params.clone()) {
                        Ok(ev) => {
                            for mirror in ms.of_client(&m.client) {
                                mirror.apply_event(&ev);
                            }
                        }
                        Err(_) => {
                            let seq = params.get("seq").and_then(Value::as_u64);
                            let sid = params.get("session_id").and_then(Value::as_str);
                            for mirror in ms.of_client(&m.client) {
                                if Some(mirror.session_id().as_str()) == sid {
                                    mirror.skip(seq);
                                }
                            }
                        }
                    }
                    continue;
                }
                let Some(id) = msg.get("id") else { continue };
                let Some(p) = pending.remove(&(m.client.clone(), m.conn, id.to_string())) else {
                    continue;
                };
                let (Some(result), Some(sid)) = (msg.get("result"), p.session_id) else {
                    continue;
                };
                match p.method.as_str() {
                    "session/subscribe" => {
                        if let (Ok(res), Some(mirror)) = (
                            serde_json::from_value::<SessionSubscribeResult>(result.clone()),
                            ms.get_or_add(&m.client, &sid),
                        ) {
                            mirror.apply_subscribe_result(&res);
                        }
                    }
                    "session/items" => {
                        let key = (m.client.clone(), sid);
                        if let (Ok(page), Some(mirror)) = (
                            serde_json::from_value::<SessionItemsResult>(result.clone()),
                            ms.mirrors.get_mut(&key),
                        ) {
                            mirror.apply_page(&page);
                        }
                    }
                    _ => {}
                }
            }
            Record::Mark(mark) if mark.kind == MarkKind::Checkpoint => {
                let keys: Vec<(String, String)> = ms
                    .order
                    .iter()
                    .filter(|(c, _)| *c == mark.client)
                    .cloned()
                    .collect();
                for key in keys {
                    if let Some(mirror) = ms.mirrors.get(&key) {
                        let v = mirror_view(mirror);
                        ms.checkpoints
                            .entry(key)
                            .or_default()
                            .insert(mark.name.clone(), v);
                    }
                }
            }
            _ => {}
        }
    }
    let views = ms
        .order
        .iter()
        .filter_map(|key| {
            let mirror = ms.mirrors.get(key)?;
            Some(ClientView {
                client: key.0.clone(),
                session_id: key.1.clone(),
                final_view: mirror_view(mirror),
                checkpoints: ms.checkpoints.get(key).cloned().unwrap_or_default(),
            })
        })
        .collect();
    ViewFile {
        scenario: t.header.scenario.clone(),
        views,
    }
}
