//! JSON-RPC over the driver's stdio: calls with timeouts, and the reader
//! that dispatches responses and routes `driver/event` notifications.

use std::sync::Arc;
use std::time::Duration;

use ac_protocol::ErrorObject;
use ac_protocol::driver::{DRIVER_EVENT_METHOD, DriverError, DriverEventParams};
use ac_protocol::framing::{FrameError, decode_line, encode_line};
use ac_protocol::jsonrpc::{Message, RpcId, RpcNotification, RpcRequest, RpcResponse};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::process::ChildStdout;
use tokio::sync::oneshot;

use crate::lines::{LineError, LineReader};
use crate::process::{Shared, internal};
use crate::route::RouteMsg;

/// Why a call got no result.
#[derive(Debug)]
pub(crate) enum CallError {
    /// The driver answered with an error.
    Rpc(ErrorObject),
    /// The process died before answering.
    Dead(String),
}

pub(crate) type Pending = oneshot::Sender<Result<Value, CallError>>;

/// Removes a pending call when the caller stops waiting (a timeout or a
/// dropped future), so its entry does not outlive the call.
struct PendingGuard<'a> {
    shared: &'a Shared,
    id: i64,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.shared.lock().pending.remove(&self.id);
    }
}

impl Shared {
    /// Calls `method` and waits up to `timeout` for the answer. A driver
    /// that does not answer in time is treated as hung and killed.
    pub(crate) async fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
        timeout: Duration,
    ) -> Result<R, DriverError> {
        let params = serde_json::to_value(params).map_err(|e| DriverError::InvalidParams {
            message: format!("could not encode `{method}` params: {e}"),
        })?;
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut g = self.lock();
            if let Some(reason) = &g.dead {
                return Err(DriverError::Crashed {
                    message: reason.clone(),
                });
            }
            g.next_id += 1;
            let id = g.next_id;
            g.pending.insert(id, tx);
            id
        };
        let _guard = PendingGuard { shared: self, id };
        let line = encode_line(&RpcRequest::new(RpcId::Number(id), method, Some(params))).map_err(
            |e| DriverError::InvalidParams {
                message: format!("could not send `{method}`: {e}"),
            },
        )?;
        if self.out.send(line).is_err() {
            self.fail("the driver's input is closed".to_owned());
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(value))) => serde_json::from_value(value).map_err(|e| {
                internal(&format!(
                    "`{}` sent an invalid result for `{method}`: {e}",
                    self.label
                ))
            }),
            Ok(Ok(Err(CallError::Rpc(e)))) => Err(DriverError::from_error_object(&e)),
            Ok(Ok(Err(CallError::Dead(message)))) => Err(DriverError::Crashed { message }),
            Ok(Err(_)) => Err(self.dead().unwrap_or_else(|| DriverError::Crashed {
                message: "driver process is gone".to_owned(),
            })),
            Err(_) => {
                let reason = format!(
                    "driver did not answer `{method}` within {} ms",
                    timeout.as_millis()
                );
                self.fail(reason.clone());
                Err(DriverError::Crashed { message: reason })
            }
        }
    }

    /// Sends a request without waiting for (or caring about) the answer.
    /// Used when a session is dropped without `close`.
    pub(crate) fn call_detached<P: Serialize>(&self, method: &str, params: &P) {
        let Ok(params) = serde_json::to_value(params) else {
            return;
        };
        let id = {
            let mut g = self.lock();
            if g.dead.is_some() {
                return;
            }
            g.next_id += 1;
            g.next_id
        };
        if let Ok(line) = encode_line(&RpcRequest::new(RpcId::Number(id), method, Some(params))) {
            let _ = self.out.send(line);
        }
    }

    fn dispatch_response(&self, r: RpcResponse) {
        let Some(RpcId::Number(id)) = r.id else {
            tracing::warn!(driver = %self.label, id = ?r.id, "driver answered with an id the host never used");
            return;
        };
        let pending = self.lock().pending.remove(&id);
        match pending {
            Some(p) => {
                let _ = p.send(r.outcome.map_err(CallError::Rpc));
            }
            // A detached call, or one whose caller gave up.
            None => tracing::debug!(driver = %self.label, id, "answer to a call nobody awaits"),
        }
    }

    fn route_event(&self, p: DriverEventParams) {
        // Events are an open union: a type newer than this host is skipped,
        // not treated as a broken driver.
        if !p.event.is_known() {
            tracing::debug!(
                driver = %self.label,
                session = %p.session_id,
                event = p.event.tag(),
                "event of an unknown type skipped"
            );
            return;
        }
        let g = self.lock();
        match g.sessions.get(&p.session_id) {
            Some(route) => {
                let _ = route.send(RouteMsg::Event(Box::new(p.event)));
            }
            None => tracing::warn!(
                driver = %self.label,
                session = %p.session_id,
                "event for an unknown driver session dropped"
            ),
        }
    }

    /// Handles one message; `Err` is a protocol error that ends the process.
    fn dispatch(&self, msg: Message) -> Result<(), String> {
        match msg {
            Message::Response(r) => self.dispatch_response(r),
            Message::Notification(RpcNotification { method, params, .. }) => {
                if method != DRIVER_EVENT_METHOD {
                    tracing::debug!(driver = %self.label, %method, "unknown notification ignored");
                    return Ok(());
                }
                let p: DriverEventParams = serde_json::from_value(params.unwrap_or(Value::Null))
                    .map_err(|e| format!("malformed `{DRIVER_EVENT_METHOD}`: {e}"))?;
                self.route_event(p);
            }
            Message::Request(r) => {
                // The driver protocol has no driver-to-host calls in version 1.
                let answer =
                    RpcResponse::error(Some(r.id), ErrorObject::method_not_found(&r.method));
                if let Ok(line) = encode_line(&answer) {
                    let _ = self.out.send(line);
                }
            }
        }
        Ok(())
    }
}

/// Reads the driver's stdout until it ends or breaks the protocol.
pub(crate) async fn read_loop(mut lines: LineReader<ChildStdout>, shared: Arc<Shared>) {
    let mut buf = Vec::new();
    loop {
        let reason = match lines.next_line(&mut buf).await {
            Ok(true) => match decode_line(&buf) {
                Ok(msg) => match shared.dispatch(msg) {
                    Ok(()) => continue,
                    Err(e) => format!("driver protocol error: {e}"),
                },
                Err(FrameError::Empty) => continue,
                Err(e) => format!("driver protocol error: {e}"),
            },
            Ok(false) => {
                // Prefer the exit status as the reason when it comes soon.
                shared.wait_exited(Duration::from_millis(500)).await;
                "driver closed its output".to_owned()
            }
            Err(LineError::TooLong { max }) => {
                format!("driver protocol error: a line exceeded {max} bytes")
            }
            Err(LineError::Io(e)) => format!("could not read from the driver: {e}"),
        };
        shared.fail(reason);
        return;
    }
}
