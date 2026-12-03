//! A JSON-RPC connection to one app-server: a writer task, a reader task
//! that routes responses to their callers, and a queue of everything else
//! (server requests, notifications, and the end of the stream) in the order
//! received.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::wire::{
    Incoming, RequestId, RpcErrorObject, notification_line, request_line, response_line,
};

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RpcError {
    /// The app-server is gone (its stdout closed).
    #[error("the app-server exited: {0}")]
    Closed(String),
    /// The app-server answered with an error.
    #[error("app-server error {}: {}", .0.code, .0.message)]
    Server(RpcErrorObject),
    /// The answer did not have the expected shape.
    #[error("unexpected answer to `{method}`: {message}")]
    Decode {
        /// The method called.
        method: String,
        /// The serde error.
        message: String,
    },
    /// No answer in time.
    #[error("the app-server did not answer `{0}` in time")]
    Timeout(String),
}

/// Something the app-server sent that is not a response.
#[derive(Debug, Clone, PartialEq)]
pub enum Inbound {
    /// A server request; answer it with [`Rpc::respond`].
    Request {
        /// Its id.
        id: RequestId,
        /// The method.
        method: String,
        /// The params.
        params: Value,
    },
    /// A notification.
    Notification {
        /// The method.
        method: String,
        /// The params.
        params: Value,
    },
    /// The stream ended; nothing follows.
    Closed(String),
}

type Pending = Arc<Mutex<HashMap<RequestId, oneshot::Sender<Result<Value, RpcErrorObject>>>>>;

/// Aborts a task when dropped.
#[derive(Debug)]
pub struct AbortOnDrop(pub JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// One connection. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Rpc {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: Arc<AtomicI64>,
    closed: Arc<AtomicBool>,
    timeout: Duration,
    #[allow(dead_code, reason = "held so the tasks stop with the last clone")]
    tasks: Arc<(AbortOnDrop, AbortOnDrop)>,
}

fn lock(
    p: &Pending,
) -> std::sync::MutexGuard<'_, HashMap<RequestId, oneshot::Sender<Result<Value, RpcErrorObject>>>> {
    // A poisoned map only means another task panicked mid-insert; the map
    // itself is still usable.
    p.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Rpc {
    /// Starts the reader and writer tasks. Returns the connection and the
    /// queue of inbound messages.
    pub fn start(
        stdin: Box<dyn AsyncWrite + Send + Unpin>,
        stdout: Box<dyn AsyncRead + Send + Unpin>,
        timeout: Duration,
    ) -> (Self, mpsc::UnboundedReceiver<Inbound>) {
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        let (in_tx, in_rx) = mpsc::unbounded_channel::<Inbound>();
        let pending: Pending = Arc::default();
        let closed = Arc::new(AtomicBool::new(false));

        let mut stdin = stdin;
        let writer = tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                let ok = stdin.write_all(line.as_bytes()).await.is_ok()
                    && stdin.write_all(b"\n").await.is_ok()
                    && stdin.flush().await.is_ok();
                if !ok {
                    break;
                }
            }
        });

        let reader = {
            let pending = pending.clone();
            let closed = closed.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                let reason = loop {
                    match lines.next_line().await {
                        Ok(Some(line)) => match Incoming::parse(&line) {
                            Some(Incoming::Response { id, result }) => {
                                if let Some(tx) = lock(&pending).remove(&id) {
                                    let _ = tx.send(result);
                                }
                            }
                            Some(Incoming::Request { id, method, params }) => {
                                let _ = in_tx.send(Inbound::Request { id, method, params });
                            }
                            Some(Incoming::Notification { method, params }) => {
                                let _ = in_tx.send(Inbound::Notification { method, params });
                            }
                            None => tracing::debug!("ignoring app-server line: {line}"),
                        },
                        Ok(None) => break "its output closed".to_owned(),
                        Err(e) => break format!("reading its output failed: {e}"),
                    }
                };
                closed.store(true, Ordering::SeqCst);
                // Dropping the senders fails every waiting call.
                lock(&pending).clear();
                let _ = in_tx.send(Inbound::Closed(reason));
            })
        };

        let rpc = Self {
            out: out_tx,
            pending,
            next: Arc::new(AtomicI64::new(0)),
            closed,
            timeout,
            tasks: Arc::new((AbortOnDrop(writer), AbortOnDrop(reader))),
        };
        (rpc, in_rx)
    }

    /// True once the app-server's output closed.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Calls a method and decodes the result.
    pub async fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R, RpcError> {
        let value = self.call_value(method, params).await?;
        serde_json::from_value(value).map_err(|e| RpcError::Decode {
            method: method.to_owned(),
            message: e.to_string(),
        })
    }

    /// Calls a method and returns the raw result.
    pub async fn call_value<P: Serialize>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<Value, RpcError> {
        let params = serde_json::to_value(params).map_err(|e| RpcError::Decode {
            method: method.to_owned(),
            message: e.to_string(),
        })?;
        let id = RequestId::Int(self.next.fetch_add(1, Ordering::SeqCst));
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id.clone(), tx);
        let closed = || RpcError::Closed("the connection is closed".into());
        if self.is_closed() {
            lock(&self.pending).remove(&id);
            return Err(closed());
        }
        if self.out.send(request_line(&id, method, &params)).is_err() {
            lock(&self.pending).remove(&id);
            return Err(closed());
        }
        match tokio::time::timeout(self.timeout, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => Err(RpcError::Server(e)),
            Ok(Err(_)) => Err(closed()),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(RpcError::Timeout(method.to_owned()))
            }
        }
    }

    /// Sends a notification.
    pub fn notify(&self, method: &str, params: &Value) {
        let _ = self.out.send(notification_line(method, params));
    }

    /// Answers a server request.
    pub fn respond(&self, id: &RequestId, result: Result<&Value, &RpcErrorObject>) {
        let _ = self.out.send(response_line(id, result));
    }
}
