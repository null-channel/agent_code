//! [`TestClient`]: an in-process client for tests.

use std::collections::VecDeque;
use std::time::Duration;

use ac_protocol::events::{EVENT_METHOD, Event};
use ac_protocol::methods::{Initialize, InitializeParams, InitializeResult, Method};
use ac_protocol::model::{ClientInfo, ClientKind};
use ac_protocol::{ErrorObject, Message, RpcId, RpcRequest, RpcResponse};
use serde_json::Value;

use crate::conn::Connection;

/// How long any wait lasts on the runtime's clock before it is looked at
/// again. Under a paused clock this passes at once whenever the runtime has
/// nothing to do.
const WAIT: Duration = Duration::from_secs(3600);

/// How long a wait must also have lasted in real time before
/// [`TestError::Timeout`]. Under a paused clock the runtime's hour can pass
/// while work it cannot see is still running (a store thread, the blocking
/// pool), so the runtime's clock alone would fail a test on a busy machine.
const REAL_WAIT: Duration = Duration::from_secs(20);

/// Why a test client call failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TestError {
    /// The server answered with an error.
    #[error("rpc error: {0}")]
    Rpc(ErrorObject),
    /// The connection closed before the answer.
    #[error("the connection closed")]
    Closed,
    /// Nothing arrived in time.
    #[error("timed out waiting for {0}")]
    Timeout(String),
    /// The answer did not decode.
    #[error("cannot decode: {0}")]
    Decode(String),
}

impl TestError {
    /// The JSON-RPC error, when the server answered with one.
    pub fn rpc(&self) -> Option<&ErrorObject> {
        match self {
            Self::Rpc(e) => Some(e),
            _ => None,
        }
    }
}

/// An in-process client. Events that arrive while it waits for a response
/// are buffered in order; take them with [`TestClient::next_event`] and
/// friends.
pub struct TestClient {
    conn: Connection,
    next_id: i64,
    events: VecDeque<Event>,
    responses: VecDeque<RpcResponse>,
    /// Who this client says it is in `initialize`.
    pub info: ClientInfo,
}

impl std::fmt::Debug for TestClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TestClient")
            .field("conn", &self.conn.id())
            .finish_non_exhaustive()
    }
}

impl TestClient {
    /// Wraps a connection.
    pub fn new(conn: Connection) -> Self {
        Self {
            conn,
            next_id: 0,
            events: VecDeque::new(),
            responses: VecDeque::new(),
            info: ClientInfo {
                name: "agentcode.test".to_owned(),
                version: "0.0.0".to_owned(),
                kind: ClientKind::Other,
            },
        }
    }

    /// The underlying connection.
    pub fn connection(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// Sends `initialize` with an optional token.
    pub async fn initialize(&mut self, token: Option<&str>) -> Result<InitializeResult, TestError> {
        let params = InitializeParams {
            protocol: ac_protocol::PROTOCOL_VERSION,
            client: self.info.clone(),
            token: token.map(str::to_owned),
            capabilities: Default::default(),
        };
        self.call::<Initialize>(params).await
    }

    /// Takes the next message from the server, sorting it into the buffers.
    async fn pump(&mut self, what: &str) -> Result<(), TestError> {
        let started = std::time::Instant::now();
        let msg = loop {
            match tokio::time::timeout(WAIT, self.conn.recv()).await {
                Ok(msg) => break msg,
                Err(_) if started.elapsed() < REAL_WAIT => {
                    // Let work outside the runtime get on before waiting again.
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(_) => return Err(TestError::Timeout(what.to_owned())),
            }
        }
        .ok_or(TestError::Closed)?;
        match msg {
            Message::Response(r) => self.responses.push_back(r),
            Message::Notification(n) if n.method == EVENT_METHOD => {
                let e: Event = serde_json::from_value(n.params.unwrap_or(Value::Null))
                    .map_err(|e| TestError::Decode(e.to_string()))?;
                self.events.push_back(e);
            }
            _ => {}
        }
        Ok(())
    }

    /// Sends a request without waiting; returns its id.
    pub async fn send(&mut self, method: &str, params: Value) -> Result<RpcId, TestError> {
        self.next_id += 1;
        let id = RpcId::Number(self.next_id);
        self.conn
            .send(Message::Request(RpcRequest::new(
                id.clone(),
                method,
                Some(params),
            )))
            .await
            .map_err(|_| TestError::Closed)?;
        Ok(id)
    }

    /// Waits for the response to `id`.
    pub async fn response(&mut self, id: &RpcId) -> Result<Value, TestError> {
        loop {
            if let Some(pos) = self
                .responses
                .iter()
                .position(|r| r.id.as_ref() == Some(id))
            {
                let r = self.responses.remove(pos).ok_or(TestError::Closed)?;
                return r.outcome.map_err(TestError::Rpc);
            }
            self.pump(&format!("the response to {id}")).await?;
        }
    }

    /// The next response that has no id (a parse error answer).
    pub async fn anonymous_response(&mut self) -> Result<RpcResponse, TestError> {
        loop {
            if let Some(pos) = self.responses.iter().position(|r| r.id.is_none()) {
                return self.responses.remove(pos).ok_or(TestError::Closed);
            }
            self.pump("a response without id").await?;
        }
    }

    /// Sends a request and waits for its result.
    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, TestError> {
        let id = self.send(method, params).await?;
        self.response(&id).await
    }

    /// Sends a typed request and decodes its result.
    pub async fn call<M: Method>(&mut self, params: M::Params) -> Result<M::Result, TestError> {
        let params = serde_json::to_value(params).map_err(|e| TestError::Decode(e.to_string()))?;
        let v = self.request(M::NAME, params).await?;
        serde_json::from_value(v).map_err(|e| TestError::Decode(e.to_string()))
    }

    /// The next event, waiting for one.
    pub async fn next_event(&mut self) -> Result<Event, TestError> {
        loop {
            if let Some(e) = self.events.pop_front() {
                return Ok(e);
            }
            self.pump("an event").await?;
        }
    }

    /// Events up to and including the first that matches.
    pub async fn events_until(
        &mut self,
        mut pred: impl FnMut(&Event) -> bool,
    ) -> Result<Vec<Event>, TestError> {
        let mut out = Vec::new();
        loop {
            let e = self.next_event().await?;
            let done = pred(&e);
            out.push(e);
            if done {
                return Ok(out);
            }
        }
    }

    /// Events up to and including the first of this type.
    pub async fn until(&mut self, event_type: &str) -> Result<Vec<Event>, TestError> {
        self.events_until(|e| e.event_type() == event_type).await
    }

    /// Events already received and not yet taken.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }

    /// Reads whatever the server has queued, without waiting, into the
    /// buffers; returns how many messages arrived.
    pub fn poll(&mut self) -> Result<usize, TestError> {
        let mut n = 0;
        while let Some(msg) = self.conn.try_recv() {
            n += 1;
            match msg {
                Message::Response(r) => self.responses.push_back(r),
                Message::Notification(nt) if nt.method == EVENT_METHOD => {
                    let e: Event = serde_json::from_value(nt.params.unwrap_or(Value::Null))
                        .map_err(|e| TestError::Decode(e.to_string()))?;
                    self.events.push_back(e);
                }
                _ => {}
            }
        }
        Ok(n)
    }

    /// Waits until the server closes the connection (draining messages).
    pub async fn closed(&mut self) -> Result<(), TestError> {
        loop {
            match self.pump("the connection to close").await {
                Err(TestError::Closed) => return Ok(()),
                Err(e) => return Err(e),
                Ok(()) => {}
            }
        }
    }
}
