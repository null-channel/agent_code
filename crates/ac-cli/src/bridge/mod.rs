//! `agentcode connect --stdio`: the bridge an editor spawns.
//!
//! It forwards line-delimited JSON-RPC between its stdin and stdout and a
//! server (the local socket, a `servers.toml` entry, a WebSocket URL, or
//! `ssh HOST agentcode connect --stdio`), and owns everything about the
//! connection the editor should not have to:
//!
//! - `bridge/status` notifications: `connecting` (with the attempt),
//!   `connected`, and `disconnected` (with the reason).
//! - The token: added to the editor's `initialize` when it carries none.
//! - Reconnecting with backoff. After a reconnect the bridge sends the
//!   editor's `initialize` again itself and swallows the answer, then
//!   reports `connected`; the editor only resubscribes. While it waits for
//!   that answer it keeps reading the editor and answers requests with the
//!   not-connected error. When the server refuses the replayed
//!   `initialize` for a reason that will not heal (a bad or expired token,
//!   a protocol it does not speak), the bridge reports `disconnected` with
//!   the reason and stops retrying; requests are answered with that reason
//!   until the editor closes its input.
//! - Before the first connection, editor messages wait for it. Once the
//!   bridge has been connected (or the first attempt failed), a request sent
//!   while disconnected is answered at once with an error, and a request in
//!   flight when the connection drops is answered with one too.

mod editor;

use std::collections::HashSet;
use std::time::Duration;

use ac_net::{ConnectionReader, ConnectionWriter};
use ac_protocol::bridge::{BRIDGE_STATUS_METHOD, BridgeState};
use ac_protocol::methods::names::INITIALIZE;
use ac_protocol::{ErrorCode, ErrorObject, Message, RpcId, RpcRequest, RpcResponse};
use futures::{SinkExt, StreamExt};

use crate::error::CliResult;
use crate::paths::Dirs;
use crate::remote::{self, Target};
use editor::{Editor, with_token};

/// How long the replayed `initialize` may take.
const REPLAY_TIMEOUT: Duration = Duration::from_secs(15);
/// The first reconnect delay; it doubles up to [`MAX_DELAY`].
const FIRST_DELAY: Duration = Duration::from_millis(200);
/// The longest delay between reconnect attempts.
const MAX_DELAY: Duration = Duration::from_secs(5);

/// Runs the bridge until the editor closes its input.
pub async fn run(target: Target, dirs: Dirs) -> CliResult {
    let editor = editor::stdio();
    Bridge {
        token: target.token().map(str::to_owned),
        label: target.label(),
        target,
        dirs,
        editor,
        init: None,
        ever_connected: false,
        buffered: Vec::new(),
        replays: 0,
    }
    .run()
    .await
}

struct Bridge {
    target: Target,
    dirs: Dirs,
    token: Option<String>,
    label: Option<String>,
    editor: Editor,
    /// The editor's `initialize`, with the token, for replaying.
    init: Option<RpcRequest>,
    ever_connected: bool,
    /// Editor messages waiting for the first connection.
    buffered: Vec<Message>,
    replays: u64,
}

/// Why a phase ended.
enum End {
    /// The editor closed its input: exit.
    EditorGone,
    /// The server connection failed or was lost.
    Lost(String),
}

/// Why connecting failed, and whether trying again could help.
struct Failure {
    why: String,
    /// True for a refusal that will not heal by itself.
    lasting: bool,
}

impl Failure {
    fn retry(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            lasting: false,
        }
    }

    fn lasting(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            lasting: true,
        }
    }
}

/// True when the server's refusal of `initialize` will be the same next
/// time: the token is unknown, expired or lacks access, or the request
/// itself (its protocol version, say) is one the server does not accept.
fn lasting(e: &ErrorObject) -> bool {
    [
        ErrorCode::UNAUTHENTICATED,
        ErrorCode::FORBIDDEN,
        ErrorCode::INVALID_PARAMS,
        ErrorCode::INVALID_REQUEST,
        ErrorCode::METHOD_NOT_FOUND,
        ErrorCode::UNSUPPORTED,
    ]
    .contains(&e.code)
}

fn delay(failures: u32) -> Duration {
    let exp = failures.saturating_sub(1).min(16);
    FIRST_DELAY.saturating_mul(1u32 << exp).min(MAX_DELAY)
}

impl Bridge {
    async fn run(mut self) -> CliResult {
        let mut failures: u32 = 0;
        loop {
            let attempt = failures + 1;
            self.status(BridgeState::Connecting, None, Some(attempt));
            let end = match self.connect().await {
                Ok(Some((reader, writer))) => {
                    failures = 0;
                    self.ever_connected = true;
                    self.status(BridgeState::Connected, None, None);
                    self.pump(reader, writer).await
                }
                Ok(None) => End::EditorGone,
                Err(f) if f.lasting => {
                    // Retrying cannot help (a bad or expired token, a
                    // protocol the server does not speak): say so and stop.
                    let why = format!("{}; not retrying", f.why);
                    self.status(BridgeState::Disconnected, Some(why.clone()), None);
                    for m in std::mem::take(&mut self.buffered) {
                        if let Message::Request(r) = m {
                            self.editor.not_connected(r.id, &why);
                        }
                    }
                    self.halted(&why).await;
                    return Ok(());
                }
                Err(f) => End::Lost(f.why),
            };
            let End::Lost(why) = end else {
                return Ok(());
            };
            failures += 1;
            self.status(BridgeState::Disconnected, Some(why.clone()), None);
            if !self.ever_connected {
                // The first attempt failed: stop holding messages back.
                self.ever_connected = true;
                for m in std::mem::take(&mut self.buffered) {
                    if let Message::Request(r) = m {
                        self.editor.not_connected(r.id, &why);
                    }
                }
            }
            if !self.wait(delay(failures), &why).await {
                return Ok(());
            }
        }
    }

    fn status(&self, state: BridgeState, message: Option<String>, attempt: Option<u32>) {
        self.editor
            .status(state, self.label.clone(), message, attempt);
    }

    /// Handles one editor message while not connected. False when the
    /// editor is gone.
    fn offline(&mut self, m: Option<Message>, why: &str) -> bool {
        let Some(m) = m else { return false };
        if self.ever_connected {
            if let Message::Request(r) = m {
                self.editor.not_connected(r.id, why);
            }
        } else {
            self.buffered.push(m);
        }
        true
    }

    /// Sleeps before the next attempt, answering the editor meanwhile.
    async fn wait(&mut self, d: Duration, why: &str) -> bool {
        let sleep = tokio::time::sleep(d);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => return true,
                m = self.editor.rx.recv() => if !self.offline(m, why) { return false },
            }
        }
    }

    /// Opens a connection and replays `initialize`. `Ok(None)` when the
    /// editor went away meanwhile.
    async fn connect(&mut self) -> Result<Option<(ConnectionReader, ConnectionWriter)>, Failure> {
        let target = self.target.clone();
        let dirs = self.dirs.clone();
        let open = remote::open(&target, &dirs);
        tokio::pin!(open);
        let conn = loop {
            tokio::select! {
                r = &mut open => break r.map_err(|e| Failure::retry(e.message))?,
                m = self.editor.rx.recv() => {
                    if !self.offline(m, "connecting") {
                        return Ok(None);
                    }
                }
            }
        };
        let (_peer, mut reader, mut writer) = conn.split();
        if let Some(init) = self.init.clone() {
            self.replays += 1;
            let id = RpcId::String(format!("agentcode-bridge/initialize/{}", self.replays));
            let req = RpcRequest {
                id: id.clone(),
                ..init
            };
            writer
                .send(Message::Request(req))
                .await
                .map_err(|e| Failure::retry(format!("sending initialize: {e}")))?;
            let Some(answer) = self.replay_answer(&mut reader, &id).await? else {
                return Ok(None);
            };
            if let Err(e) = answer.outcome {
                let why = format!(
                    "the server refused initialize: {}",
                    crate::error::rpc_text(&e)
                );
                return Err(if lasting(&e) {
                    Failure::lasting(why)
                } else {
                    Failure::retry(why)
                });
            }
        }
        Ok(Some((reader, writer)))
    }

    /// Waits for the answer to the replayed `initialize`, answering the
    /// editor's requests meanwhile with "not connected". `Ok(None)` when the
    /// editor went away.
    async fn replay_answer(
        &mut self,
        reader: &mut ConnectionReader,
        id: &RpcId,
    ) -> Result<Option<RpcResponse>, Failure> {
        let deadline = tokio::time::sleep(REPLAY_TIMEOUT);
        tokio::pin!(deadline);
        let no_answer = || Failure::retry("the server did not answer initialize");
        loop {
            tokio::select! {
                () = &mut deadline => return Err(no_answer()),
                m = self.editor.rx.recv() => {
                    if !self.offline(m, "reconnecting") {
                        return Ok(None);
                    }
                }
                item = reader.next() => match item {
                    Some(Ok(Message::Response(r))) if r.id.as_ref() == Some(id) => {
                        return Ok(Some(r));
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) if !e.is_fatal() => {}
                    Some(Err(_)) | None => return Err(no_answer()),
                },
            }
        }
    }

    /// After a refusal that will not heal: no more attempts. The editor's
    /// requests are answered with the reason until it closes its input.
    async fn halted(&mut self, why: &str) {
        while let Some(m) = self.editor.rx.recv().await {
            if let Message::Request(r) = m {
                self.editor.not_connected(r.id, why);
            }
        }
    }

    /// Forwards in both directions until either side ends.
    async fn pump(&mut self, mut reader: ConnectionReader, mut writer: ConnectionWriter) -> End {
        let mut pending: HashSet<RpcId> = HashSet::new();
        let mut queue = std::mem::take(&mut self.buffered);
        let end = 'outer: loop {
            for m in queue.drain(..) {
                if let Err(why) = self.forward(m, &mut writer, &mut pending).await {
                    break 'outer End::Lost(why);
                }
            }
            tokio::select! {
                m = self.editor.rx.recv() => match m {
                    Some(m) => queue.push(m),
                    None => {
                        let _ = writer.close().await;
                        break End::EditorGone;
                    }
                },
                s = reader.next() => match s {
                    Some(Ok(m)) => self.on_server(m, &mut pending),
                    Some(Err(e)) if !e.is_fatal() => {
                        tracing::debug!(error = %e, "skipping a malformed message from the server");
                    }
                    Some(Err(e)) => break End::Lost(e.to_string()),
                    None => break End::Lost("the server closed the connection".to_owned()),
                },
            }
        };
        if let End::Lost(why) = &end {
            for id in pending.drain() {
                self.editor.not_connected(id, why);
            }
        }
        end
    }

    async fn forward(
        &mut self,
        m: Message,
        writer: &mut ConnectionWriter,
        pending: &mut HashSet<RpcId>,
    ) -> Result<(), String> {
        let m = match m {
            Message::Request(r) => {
                let r = if r.method == INITIALIZE {
                    let r = with_token(r, self.token.as_deref());
                    self.init = Some(r.clone());
                    r
                } else {
                    r
                };
                pending.insert(r.id.clone());
                Message::Request(r)
            }
            other => other,
        };
        let id = match &m {
            Message::Request(r) => Some(r.id.clone()),
            _ => None,
        };
        if let Err(e) = writer.send(m).await {
            let why = format!("sending to the server failed: {e}");
            if let Some(id) = id {
                pending.remove(&id);
                self.editor.not_connected(id, &why);
            }
            return Err(why);
        }
        Ok(())
    }

    fn on_server(&mut self, m: Message, pending: &mut HashSet<RpcId>) {
        let m = match m {
            Message::Response(r) => {
                match &r.id {
                    Some(id) if pending.remove(id) => {}
                    Some(RpcId::String(s)) if s.starts_with("agentcode-bridge/") => return,
                    _ => {}
                }
                Message::Response(r)
            }
            // A bridge on the far side of ssh reports its own connection:
            // pass it on (the editor resubscribes after it reconnects),
            // naming the server as this bridge knows it.
            Message::Notification(mut n) if n.method == BRIDGE_STATUS_METHOD => {
                if let (Some(label), Some(serde_json::Value::Object(p))) =
                    (&self.label, &mut n.params)
                    && p.get("server").is_none_or(serde_json::Value::is_null)
                {
                    p.insert(
                        "server".to_owned(),
                        serde_json::Value::String(label.clone()),
                    );
                }
                Message::Notification(n)
            }
            other => other,
        };
        self.editor.send(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_grow_and_cap() {
        assert_eq!(delay(1), Duration::from_millis(200));
        assert_eq!(delay(2), Duration::from_millis(400));
        assert_eq!(delay(10), MAX_DELAY);
    }
}
