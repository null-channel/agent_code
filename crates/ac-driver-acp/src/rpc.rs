//! JSON-RPC 2.0 over the agent's stdio: newline-delimited JSON, as ACP's
//! stdio transport specifies.
//!
//! Three tasks run per connection: a writer that owns the agent's stdin, a
//! reader that parses stdout lines into [`Incoming`] messages for the
//! session's pump (in order, responses included, so a `session/prompt`
//! response is never handled before the updates sent ahead of it), and an
//! optional stderr reader keeping a tail for error messages. A write that
//! fails ends the connection like a closed output does.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ac_protocol::error::ErrorObject;
use ac_protocol::framing::decode_line;
use ac_protocol::jsonrpc::{Message, RpcId, RpcNotification, RpcRequest, RpcResponse};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::connect::AgentIo;

/// The longest line accepted from the agent (64 MiB), so a runaway agent
/// cannot exhaust memory with one unterminated line.
const MAX_LINE: usize = 64 * 1024 * 1024;
/// How much of the agent's stderr is kept for error messages.
const STDERR_TAIL: usize = 4096;

/// What the reader hands the pump.
#[derive(Debug)]
pub(crate) enum Incoming {
    /// One parsed message.
    Message(Message),
    /// The agent's stdout closed or failed; nothing follows.
    Closed(String),
}

/// Who waits for the response to a request we sent.
#[derive(Debug)]
pub(crate) enum Waiter {
    /// A caller awaiting the result.
    Call(oneshot::Sender<Result<Value, ErrorObject>>),
    /// A `session/prompt` for this turn id; the pump ends the turn.
    Prompt(String),
}

/// Why a call to the agent failed.
#[derive(Debug, Clone, thiserror::Error)]
pub(crate) enum RpcError {
    #[error("the agent's connection is closed")]
    Closed,
    #[error("the agent did not answer `{0}` in time")]
    Timeout(String),
    #[error("{0}")]
    Remote(ErrorObject),
    #[error("could not encode the request: {0}")]
    Encode(String),
    #[error("unexpected result: {0}")]
    BadResult(String),
}

/// A handle for sending to the agent. Cheap to clone.
#[derive(Debug, Clone)]
pub(crate) struct Connection {
    out: mpsc::UnboundedSender<Vec<u8>>,
    pending: Arc<Mutex<HashMap<i64, Waiter>>>,
    next: Arc<AtomicI64>,
    closed: Arc<AtomicBool>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Connection {
    fn write<T: Serialize>(&self, msg: &T) -> Result<(), RpcError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(RpcError::Closed);
        }
        let line =
            ac_protocol::framing::encode_line(msg).map_err(|e| RpcError::Encode(e.to_string()))?;
        self.out.send(line).map_err(|_| RpcError::Closed)
    }

    fn params<P: Serialize>(params: &P) -> Result<Option<Value>, RpcError> {
        let v = serde_json::to_value(params).map_err(|e| RpcError::Encode(e.to_string()))?;
        Ok(if v.is_null() { None } else { Some(v) })
    }

    fn send_request(
        &self,
        method: &str,
        params: Option<Value>,
        waiter: Waiter,
    ) -> Result<i64, RpcError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.pending).insert(id, waiter);
        let req = RpcRequest::new(RpcId::Number(id), method, params);
        if let Err(e) = self.write(&req) {
            lock(&self.pending).remove(&id);
            return Err(e);
        }
        Ok(id)
    }

    /// Sends a request and waits for its result.
    pub async fn request<P: Serialize>(
        &self,
        method: &str,
        params: &P,
        timeout: Option<Duration>,
    ) -> Result<Value, RpcError> {
        let (tx, rx) = oneshot::channel();
        let id = self.send_request(method, Self::params(params)?, Waiter::Call(tx))?;
        let result = match timeout {
            Some(t) => match tokio::time::timeout(t, rx).await {
                Ok(r) => r,
                Err(_) => {
                    lock(&self.pending).remove(&id);
                    return Err(RpcError::Timeout(method.to_owned()));
                }
            },
            None => rx.await,
        };
        match result {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(RpcError::Remote(e)),
            Err(_) => Err(RpcError::Closed),
        }
    }

    /// [`Connection::request`] with a typed result.
    pub async fn request_typed<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
        timeout: Option<Duration>,
    ) -> Result<R, RpcError> {
        let v = self.request(method, params, timeout).await?;
        // A `null` result reads as `{}` for responses whose fields are all
        // optional.
        let v = if v.is_null() {
            Value::Object(Default::default())
        } else {
            v
        };
        serde_json::from_value(v).map_err(|e| RpcError::BadResult(format!("{method}: {e}")))
    }

    /// Sends `session/prompt`; its response goes to the pump as the end of
    /// `turn_id`.
    pub fn request_prompt<P: Serialize>(&self, params: &P, turn_id: &str) -> Result<(), RpcError> {
        self.send_request(
            "session/prompt",
            Self::params(params)?,
            Waiter::Prompt(turn_id.to_owned()),
        )
        .map(|_| ())
    }

    /// Sends a notification.
    pub fn notify<P: Serialize>(&self, method: &str, params: &P) -> Result<(), RpcError> {
        self.write(&RpcNotification::new(method, Self::params(params)?))
    }

    /// Answers a request the agent sent.
    pub fn respond(&self, id: RpcId, result: Result<Value, ErrorObject>) {
        let resp = match result {
            Ok(v) => RpcResponse::success(id, v),
            Err(e) => RpcResponse::error(Some(id), e),
        };
        if let Err(e) = self.write(&resp) {
            tracing::debug!("could not answer the agent: {e}");
        }
    }

    /// Takes the waiter for a response id.
    pub fn take_waiter(&self, id: &Option<RpcId>) -> Option<Waiter> {
        match id {
            Some(RpcId::Number(n)) => lock(&self.pending).remove(n),
            _ => None,
        }
    }

    /// Marks the connection closed and drops every waiter (their callers
    /// see [`RpcError::Closed`]).
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        lock(&self.pending).clear();
    }
}

/// The running I/O of one connection.
pub(crate) struct IoTasks {
    pub tasks: Vec<JoinHandle<()>>,
    pub stderr_tail: Arc<Mutex<String>>,
}

impl IoTasks {
    /// The last part of the agent's stderr, trimmed.
    pub fn stderr_tail(&self) -> String {
        lock(&self.stderr_tail).trim().to_owned()
    }
}

/// Starts the writer, reader and stderr tasks for an agent's I/O.
pub(crate) fn start(io: AgentIo) -> (Connection, mpsc::Receiver<Incoming>, IoTasks) {
    let AgentIo {
        mut writer,
        reader,
        stderr,
    } = io;
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let (in_tx, in_rx) = mpsc::channel::<Incoming>(1024);
    let closed = Arc::new(AtomicBool::new(false));
    let conn = Connection {
        out: out_tx,
        pending: Arc::new(Mutex::new(HashMap::new())),
        next: Arc::new(AtomicI64::new(0)),
        closed: closed.clone(),
    };
    let writer_in = in_tx.clone();
    let writer_task = tokio::spawn(async move {
        while let Some(line) = out_rx.recv().await {
            let written = match writer.write_all(&line).await {
                Ok(()) => writer.flush().await,
                Err(e) => Err(e),
            };
            if let Err(e) = written {
                closed.store(true, Ordering::Release);
                // Nothing more can reach the agent: end the session as if
                // its output had closed, so a request already queued (a
                // `session/prompt`) does not wait forever.
                let _ = writer_in
                    .send(Incoming::Closed(format!(
                        "writing to the agent failed: {e}"
                    )))
                    .await;
                return;
            }
        }
        let _ = writer.shutdown().await;
    });
    let reader_task = tokio::spawn(read_loop(reader, in_tx));
    let stderr_tail = Arc::new(Mutex::new(String::new()));
    let mut tasks = vec![writer_task, reader_task];
    if let Some(stderr) = stderr {
        tasks.push(tokio::spawn(stderr_loop(stderr, stderr_tail.clone())));
    }
    (conn, in_rx, IoTasks { tasks, stderr_tail })
}

async fn read_loop(reader: Box<dyn AsyncRead + Send + Unpin>, tx: mpsc::Sender<Incoming>) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let why = loop {
        line.clear();
        match read_line(&mut reader, &mut line).await {
            Ok(0) => break "the agent closed its output".to_owned(),
            Ok(_) => {}
            Err(e) => break format!("reading from the agent failed: {e}"),
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match decode_line(&line) {
            Ok(msg) => {
                if tx.send(Incoming::Message(msg)).await.is_err() {
                    return;
                }
            }
            // Agents sometimes print logs on stdout; skip what is not
            // JSON-RPC instead of failing the session.
            Err(e) => tracing::debug!("skipping a line from the agent that is not JSON-RPC: {e}"),
        }
    };
    let _ = tx.send(Incoming::Closed(why)).await;
}

/// Reads one line (up to `\n`), refusing lines longer than [`MAX_LINE`].
async fn read_line<R: AsyncBufReadExt + Unpin>(
    r: &mut R,
    out: &mut Vec<u8>,
) -> std::io::Result<usize> {
    loop {
        let buf = r.fill_buf().await?;
        if buf.is_empty() {
            return Ok(out.len());
        }
        let (take, done) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        out.extend_from_slice(&buf[..take]);
        r.consume(take);
        if out.len() > MAX_LINE {
            return Err(std::io::Error::other(
                "a line from the agent exceeds 64 MiB",
            ));
        }
        if done {
            return Ok(out.len());
        }
    }
}

async fn stderr_loop(mut stderr: Box<dyn AsyncRead + Send + Unpin>, tail: Arc<Mutex<String>>) {
    // Raw chunks, not lines: the agent's stderr is drained to the end
    // whatever it holds (invalid UTF-8, a line without end), so the agent
    // never blocks on a full pipe.
    let mut buf = vec![0u8; 8192];
    loop {
        let n = match stderr.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let text = String::from_utf8_lossy(&buf[..n]);
        tracing::debug!(target: "ac_driver_acp::agent_stderr", "{}", text.trim_end());
        let mut t = lock(&tail);
        t.push_str(&text);
        if t.len() > STDERR_TAIL {
            let mut cut = t.len() - STDERR_TAIL;
            while !t.is_char_boundary(cut) {
                cut += 1;
            }
            t.drain(..cut);
        }
    }
}
