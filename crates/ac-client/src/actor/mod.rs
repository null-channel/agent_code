//! The connection task: one per [`crate::Client`]. It owns the transport,
//! reconnects with backoff, and keeps calls and subscriptions alive across
//! connections.

mod feed;
mod handshake;
mod routing;
mod state;
mod sub;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior};

use handshake::Attempt;
pub(crate) use handshake::Pairing;
pub(crate) use state::State;

use crate::command::Command;
use crate::config::ClientConfig;
use crate::error::ConnectError;
use crate::status::{ConnectionStatus, Handshake};
use crate::transport::{BoxTransport, Connector};

/// State shared between the task and the handles.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    /// Why the client stopped, once it has.
    pub(crate) stop_error: Mutex<Option<ConnectError>>,
    /// The token from a redeemed pairing code.
    pub(crate) paired_token: Mutex<Option<String>>,
}

pub(crate) struct Actor {
    pub(crate) connector: Arc<dyn Connector>,
    pub(crate) config: Arc<ClientConfig>,
    pub(crate) cmd_rx: mpsc::UnboundedReceiver<Command>,
    pub(crate) status: watch::Sender<ConnectionStatus>,
    pub(crate) shared: Arc<Shared>,
    /// Give up if the very first attempt fails.
    pub(crate) fail_fast: bool,
    pub(crate) token: Option<String>,
    pub(crate) pairing: Option<Pairing>,
    pub(crate) state: State,
    pub(crate) connections: u64,
}

/// Why a connection ended.
enum End {
    /// The connection was lost; reconnect.
    Lost(String),
    /// The client was closed or dropped.
    Closed,
}

impl Actor {
    pub(crate) async fn run(mut self) {
        let mut failures: u32 = 0;
        let mut ever_connected = false;
        let mut last_reason;
        loop {
            self.status.send_replace(ConnectionStatus::Connecting {
                attempt: failures + 1,
            });
            let attempt = Attempt {
                connector: self.connector.clone(),
                config: self.config.clone(),
                token: self.token.clone(),
                pairing: self.pairing.clone(),
                connection: self.connections + 1,
            };
            let outcome = {
                let fut = handshake::connect(attempt);
                tokio::pin!(fut);
                loop {
                    tokio::select! {
                        r = &mut fut => break Some(r),
                        cmd = self.cmd_rx.recv() => match cmd {
                            Some(cmd) => {
                                self.state.handle_command(cmd);
                                if self.state.closed { break None; }
                            }
                            None => break None,
                        },
                    }
                }
            };
            let Some(outcome) = outcome else {
                return self.stop(ConnectError::Closed);
            };
            match outcome {
                Ok((transport, hs)) => {
                    ever_connected = true;
                    self.connections = hs.connection;
                    if let Some(p) = &hs.paired {
                        self.token = Some(p.secret.clone());
                        self.pairing = None;
                        if let Ok(mut t) = self.shared.paired_token.lock() {
                            *t = Some(p.secret.clone());
                        }
                    }
                    let up = Instant::now();
                    match self.serve(transport, hs).await {
                        End::Closed => return self.stop(ConnectError::Closed),
                        End::Lost(reason) => last_reason = reason,
                    }
                    // Only a connection that stayed up resets the backoff:
                    // one that drops at once counts as a failed attempt, so
                    // a server that accepts and drops cannot cause a
                    // reconnect storm, and `max_attempts` still applies.
                    if up.elapsed() >= self.config.stable_after {
                        failures = 0;
                    } else {
                        failures += 1;
                        if !self.config.backoff.allows(failures) {
                            return self.stop(ConnectError::GaveUp {
                                attempts: failures,
                                last: last_reason,
                            });
                        }
                    }
                }
                Err(e) => {
                    tracing::debug!(error = %e, "connection attempt failed");
                    if e.is_fatal() || (self.fail_fast && !ever_connected) {
                        return self.stop(e);
                    }
                    failures += 1;
                    if !self.config.backoff.allows(failures) {
                        return self.stop(ConnectError::GaveUp {
                            attempts: failures,
                            last: e.to_string(),
                        });
                    }
                    last_reason = e.to_string();
                }
            }
            let delay = self.config.backoff.delay(failures.max(1));
            self.status.send_replace(ConnectionStatus::Disconnected {
                reason: last_reason,
                retry_in: Some(delay),
            });
            if !self.wait(delay).await {
                return self.stop(ConnectError::Closed);
            }
        }
    }

    /// Sleeps while still handling commands. False when the client closed.
    async fn wait(&mut self, delay: Duration) -> bool {
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => return true,
                cmd = self.cmd_rx.recv() => match cmd {
                    Some(cmd) => {
                        self.state.handle_command(cmd);
                        if self.state.closed { return false; }
                    }
                    None => return false,
                },
            }
        }
    }

    /// Runs one connection until it ends.
    async fn serve(&mut self, transport: BoxTransport, hs: Handshake) -> End {
        let BoxTransport {
            mut stream,
            mut sink,
        } = transport;
        self.state.on_connected();
        self.status
            .send_replace(ConnectionStatus::Connected(Arc::new(hs)));
        let period = self.config.keepalive.unwrap_or(Duration::from_secs(3600));
        let mut ticker = tokio::time::interval_at(Instant::now() + period, period);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let end = loop {
            let mut failed = None;
            for msg in self.state.take_outbox() {
                // A peer that stops reading blocks the send; the task reads
                // nothing meanwhile, so a send must not wait forever.
                match tokio::time::timeout(self.config.send_timeout, sink.send(msg)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        failed = Some(format!("send failed: {e}"));
                        break;
                    }
                    Err(_) => {
                        failed = Some("send timed out: the peer is not reading".to_owned());
                        break;
                    }
                }
            }
            if let Some(reason) = failed {
                break End::Lost(reason);
            }
            let retry = self.state.next_retry();
            tokio::select! {
                cmd = self.cmd_rx.recv() => match cmd {
                    Some(cmd) => {
                        self.state.handle_command(cmd);
                        if self.state.closed { break End::Closed; }
                    }
                    None => break End::Closed,
                },
                msg = stream.next() => match msg {
                    Some(Ok(msg)) => self.state.handle_message(msg),
                    Some(Err(e)) => break End::Lost(format!("transport error: {e}")),
                    None => break End::Lost("connection closed".into()),
                },
                () = sleep_until_some(retry), if retry.is_some() => {
                    self.state.retry_due(Instant::now());
                }
                _ = ticker.tick(), if self.config.keepalive.is_some() => {
                    if self.state.ping.is_some() {
                        break End::Lost("keepalive ping unanswered".into());
                    }
                    self.state.send_ping();
                }
            }
        };
        // Dropped rather than closed: a close handshake on a dead connection
        // could hang.
        drop((sink, stream));
        self.state.on_disconnected();
        end
    }

    fn stop(mut self, err: ConnectError) {
        let reason = err.to_string();
        if let Ok(mut e) = self.shared.stop_error.lock() {
            *e = Some(err);
        }
        self.state.shut_down(&reason);
        self.status.send_replace(ConnectionStatus::Disconnected {
            reason,
            retry_in: None,
        });
        // Fail calls that raced with the shutdown.
        self.cmd_rx.close();
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            self.state.closed = true;
            self.state.handle_command(cmd);
        }
    }
}

/// Sleeps until `at`; never wakes for `None`.
async fn sleep_until_some(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}
