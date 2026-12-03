//! [`RecClient`]: a client whose every message is logged.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use ac_protocol::events::{EVENT_METHOD, Event};
use ac_protocol::{ErrorObject, Message, RpcId, RpcRequest, RpcResponse};
use ac_server::{Connection, PeerInfo};
use serde_json::{Value, json};

use super::{FixtureError, Log, REAL_WAIT, SETTLE, WAIT};
use crate::format::{ClientLabel, Direction, Mark, MarkKind, MessageRecord, Record};

/// A recording client: an in-process connection to the server whose
/// messages are all logged.
pub struct RecClient {
    label: String,
    name: String,
    kind: String,
    token: Option<String>,
    peer: PeerInfo,
    conn_no: u32,
    conn: Option<Connection>,
    server: ac_server::Server,
    next_id: i64,
    events: VecDeque<Event>,
    responses: VecDeque<RpcResponse>,
    seqs: HashMap<String, u64>,
    log: Rc<RefCell<Log>>,
}

impl std::fmt::Debug for RecClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecClient")
            .field("label", &self.label)
            .field("conn", &self.conn_no)
            .finish_non_exhaustive()
    }
}

impl RecClient {
    pub(super) fn new(
        who: ClientLabel,
        peer: PeerInfo,
        server: ac_server::Server,
        log: Rc<RefCell<Log>>,
    ) -> Self {
        Self {
            label: who.label,
            name: who.name,
            kind: who.kind,
            token: None,
            conn_no: 1,
            conn: Some(server.connect(peer.clone())),
            peer,
            server,
            next_id: 0,
            events: VecDeque::new(),
            responses: VecDeque::new(),
            seqs: HashMap::new(),
            log,
        }
    }

    /// Uses this token in `initialize` from now on.
    pub fn set_token(&mut self, token: &str) {
        self.token = Some(token.to_owned());
    }

    fn push(&self, dir: Direction, message: Value) {
        let mut log = self.log.borrow_mut();
        let t = log.t();
        log.records.push(Record::Message(MessageRecord {
            dir,
            client: self.label.clone(),
            conn: self.conn_no,
            t,
            message,
        }));
    }

    fn push_mark(&self, kind: MarkKind, name: &str) {
        let mut log = self.log.borrow_mut();
        let t = log.t();
        log.records.push(Record::Mark(Mark {
            kind,
            name: name.to_owned(),
            client: self.label.clone(),
            conn: self.conn_no,
            t,
        }));
    }

    /// Records a checkpoint: the expected view at this point is written to
    /// the view file under `name`.
    pub fn checkpoint(&self, name: &str) {
        self.push_mark(MarkKind::Checkpoint, name);
    }

    /// Sends `initialize`.
    pub async fn initialize(&mut self) -> Result<Value, FixtureError> {
        let mut params = json!({
            "protocol": ac_protocol::PROTOCOL_VERSION,
            "client": {"name": self.name, "version": "0.1.0", "kind": self.kind},
            "capabilities": {}
        });
        if let Some(t) = &self.token {
            params["token"] = Value::String(t.clone());
        }
        self.call("initialize", params).await
    }

    /// Sends a request without waiting; returns its id. First lets the
    /// server settle, so the request starts when nothing else is in flight
    /// and its response has one possible place among the events.
    pub async fn send(&mut self, method: &str, params: Value) -> Result<RpcId, FixtureError> {
        tokio::time::sleep(SETTLE).await;
        self.next_id += 1;
        let id = RpcId::Number(self.next_id);
        let req = RpcRequest::new(id.clone(), method, Some(params));
        let msg = Message::Request(req);
        self.push(Direction::ToServer, msg.to_value());
        let conn = self
            .conn
            .as_ref()
            .ok_or_else(|| FixtureError::Closed(method.to_owned()))?;
        conn.send(msg)
            .await
            .map_err(|_| FixtureError::Closed(method.to_owned()))?;
        Ok(id)
    }

    fn sort(&mut self, msg: Message) -> Result<(), FixtureError> {
        self.push(Direction::ToClient, msg.to_value());
        match msg {
            Message::Response(r) => self.responses.push_back(r),
            Message::Notification(n) if n.method == EVENT_METHOD => {
                let e: Event = serde_json::from_value(n.params.unwrap_or(Value::Null))
                    .map_err(|e| FixtureError::Decode(e.to_string()))?;
                if let (Some(sid), Some(seq)) = (&e.session_id, e.seq) {
                    self.saw_seq(sid.as_str(), seq);
                }
                self.events.push_back(e);
            }
            _ => {}
        }
        Ok(())
    }

    async fn pump(&mut self, what: &str) -> Result<(), FixtureError> {
        let conn = self
            .conn
            .as_mut()
            .ok_or_else(|| FixtureError::Closed(what.to_owned()))?;
        // Under the paused clock the runtime's wait can pass while work it
        // cannot see (a store thread) is still running, so only give up once
        // real time has passed as well.
        let started = std::time::Instant::now();
        let msg = loop {
            match tokio::time::timeout(WAIT, conn.recv()).await {
                Ok(msg) => break msg,
                Err(_) if started.elapsed() < REAL_WAIT => {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(_) => return Err(FixtureError::Timeout(what.to_owned())),
            }
        }
        .ok_or_else(|| FixtureError::Closed(what.to_owned()))?;
        self.sort(msg)
    }

    /// Waits for the response to `id`: the result, or the server's error.
    pub async fn response(
        &mut self,
        id: &RpcId,
    ) -> Result<Result<Value, ErrorObject>, FixtureError> {
        loop {
            if let Some(pos) = self
                .responses
                .iter()
                .position(|r| r.id.as_ref() == Some(id))
            {
                let r = self
                    .responses
                    .remove(pos)
                    .ok_or_else(|| FixtureError::Closed(id.to_string()))?;
                return Ok(r.outcome);
            }
            self.pump(&format!("the response to request {id}")).await?;
        }
    }

    /// Sends a request and waits for its result; an error answer fails.
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, FixtureError> {
        let id = self.send(method, params).await?;
        self.response(&id)
            .await?
            .map_err(|error| FixtureError::Rpc {
                method: method.to_owned(),
                error,
            })
    }

    /// Sends a request that must fail; returns the error.
    pub async fn call_err(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<ErrorObject, FixtureError> {
        let id = self.send(method, params).await?;
        match self.response(&id).await? {
            Ok(v) => Err(FixtureError::Unexpected(format!(
                "`{method}` succeeded with {v}"
            ))),
            Err(e) => Ok(e),
        }
    }

    /// Events up to and including the first that matches.
    pub async fn until_event(
        &mut self,
        mut pred: impl FnMut(&Event) -> bool,
    ) -> Result<Vec<Event>, FixtureError> {
        let mut out = Vec::new();
        loop {
            while let Some(e) = self.events.pop_front() {
                let done = pred(&e);
                out.push(e);
                if done {
                    return Ok(out);
                }
            }
            self.pump("an event").await?;
        }
    }

    /// Events up to and including the first of this type.
    pub async fn until(&mut self, event_type: &str) -> Result<Vec<Event>, FixtureError> {
        self.until_event(|e| e.event_type() == event_type).await
    }

    /// Lets the server finish what it is doing (a short virtual pause),
    /// then takes everything queued for this client.
    pub async fn settle(&mut self) -> Result<(), FixtureError> {
        tokio::time::sleep(SETTLE).await;
        self.drain()
    }

    /// Takes everything already queued for this client, without waiting.
    pub fn drain(&mut self) -> Result<(), FixtureError> {
        while let Some(msg) = self.conn.as_mut().and_then(Connection::try_recv) {
            self.sort(msg)?;
        }
        self.events.clear();
        Ok(())
    }

    /// Drops the connection (a network failure, a closed laptop).
    /// Whatever the server queued for it and the client had not read is
    /// lost.
    pub fn disconnect(&mut self, name: &str) {
        self.push_mark(MarkKind::Disconnect, name);
        if let Some(c) = self.conn.take() {
            c.close();
        }
        self.events.clear();
        self.responses.clear();
    }

    /// Opens a new connection under the same label and sends `initialize`.
    pub async fn reconnect(&mut self) -> Result<Value, FixtureError> {
        self.conn_no += 1;
        self.conn = Some(self.server.connect(self.peer.clone()));
        self.initialize().await
    }

    /// Reads until the server closes the connection, then marks it.
    pub async fn wait_closed(&mut self, name: &str) -> Result<(), FixtureError> {
        loop {
            match self.pump("the connection to close").await {
                Err(FixtureError::Closed(_)) => break,
                Err(e) => return Err(e),
                Ok(()) => {}
            }
        }
        self.push_mark(MarkKind::Closed, name);
        self.conn = None;
        Ok(())
    }

    /// The highest `seq` this client has seen for a session: from events,
    /// and from subscribe results through [`RecClient::subscribe`].
    pub fn last_seq(&self, session_id: &str) -> Option<u64> {
        self.seqs.get(session_id).copied()
    }

    fn saw_seq(&mut self, session_id: &str, seq: u64) {
        let e = self.seqs.entry(session_id.to_owned()).or_insert(seq);
        *e = (*e).max(seq);
    }

    /// `session/subscribe`; remembers the result's `last_seq`.
    pub async fn subscribe(
        &mut self,
        session_id: &str,
        after_seq: Option<u64>,
        window: Option<Value>,
    ) -> Result<Value, FixtureError> {
        let mut params = json!({ "session_id": session_id });
        if let Some(a) = after_seq {
            params["after_seq"] = json!(a);
        }
        if let Some(w) = window {
            params["window"] = w;
        }
        let r = self.call("session/subscribe", params).await?;
        if let Some(last) = r.get("last_seq").and_then(Value::as_u64) {
            self.saw_seq(session_id, last);
        }
        Ok(r)
    }
}
