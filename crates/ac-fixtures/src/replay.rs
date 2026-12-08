//! The stdio replayer: stands in for the bridge (`agentcode connect
//! --stdio`) by playing one client's side of a transcript.
//!
//! It reads line-delimited JSON-RPC from the client and writes the recorded
//! server messages back:
//!
//! - Each request the client sends must match the next recorded request of
//!   that client by method; the recorded response is sent with the
//!   caller's request id substituted.
//! - Recorded notifications are sent in order, as fast as possible or paced
//!   by the recorded virtual times.
//! - At a `disconnect` mark it behaves like the bridge after a reconnect:
//!   `bridge/status` `disconnected`, `connecting`, `connected`, and it
//!   answers the recorded `initialize` of the new connection itself, so the
//!   client only has to resubscribe.
//! - At a `closed` mark (the server closed the connection) it sends
//!   `bridge/status` `disconnected` and stops.
//! - With a cut point it stops at that mark and closes its output.
//! - `machine/list` and `workspace/status` requests the transcript does not
//!   expect at that point are answered beside it, as a server with no
//!   machines and a session outside git would answer (clients ask them
//!   when the handshake says `capabilities.machines`).
//! - Anything else the transcript does not expect is answered with an
//!   error response and reported; the replay then fails.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::time::Duration;

use serde_json::{Value, json};

use crate::canon;
use crate::format::{Direction, MarkKind, Record, Transcript};

/// How fast recorded server messages are sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    /// As fast as possible.
    Fast,
    /// Keeping the recorded gaps, divided by `speed` (2.0 is twice as
    /// fast).
    Realtime {
        /// The speed-up factor; at least 0.001.
        speed: f64,
    },
}

/// Replay options.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayOptions {
    /// The client label to play; the first client of the header when absent.
    pub client: Option<String>,
    /// Pacing.
    pub pace: Pace,
    /// Stop at the mark with this name and close the output.
    pub cut_at: Option<String>,
    /// After the transcript ends, keep reading until the client closes its
    /// input, failing on any further request.
    pub wait_for_eof: bool,
}

impl Default for ReplayOptions {
    fn default() -> Self {
        Self {
            client: None,
            pace: Pace::Fast,
            cut_at: None,
            wait_for_eof: true,
        }
    }
}

/// How a replay ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayEnd {
    /// Every record was played.
    Finished,
    /// Stopped at the cut mark.
    Cut(String),
    /// The recorded server closed the connection.
    Closed(String),
}

/// Why a replay failed.
#[derive(Debug, thiserror::Error)]
pub enum ReplayError {
    /// The client sent something the transcript does not expect.
    #[error("unexpected message from the client (record {record}): expected {expected}, got {got}")]
    Unexpected {
        /// The 1-based line of the record that was due in the transcript
        /// file (0 after the end).
        record: usize,
        /// What the transcript expected.
        expected: String,
        /// What arrived.
        got: String,
    },
    /// The client closed its input while a request was still expected.
    #[error("the client closed its input; the transcript expected {expected} (record {record})")]
    ClientClosed {
        /// The 1-based line of the expected record.
        record: usize,
        /// What the transcript expected.
        expected: String,
    },
    /// No such client in the transcript.
    #[error("no client `{0}` in the transcript")]
    NoClient(String),
    /// The cut point names no mark of the played client.
    #[error("no mark `{mark}` of client `{client}` in the transcript")]
    NoMark {
        /// The mark asked for.
        mark: String,
        /// The client played.
        client: String,
    },
    /// Reading or writing failed.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// The answer to a request the replayer answers beside the transcript: a
/// server that relays no machines, and a session outside git.
fn aside(method: &str) -> Option<Value> {
    match method {
        "machine/list" => Some(json!({"machines": []})),
        "workspace/status" => Some(json!({"git": false})),
        _ => None,
    }
}

fn bridge_status(state: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "bridge/status", "params": {"state": state}})
}

struct Player<'a, R, W> {
    input: R,
    output: W,
    opts: &'a ReplayOptions,
    last_t: u64,
}

impl<R: BufRead, W: Write> Player<'_, R, W> {
    fn send(&mut self, v: &Value) -> Result<(), ReplayError> {
        self.output.write_all(canon::compact(v).as_bytes())?;
        self.output.write_all(b"\n")?;
        self.output.flush()?;
        Ok(())
    }

    fn pace(&mut self, t: u64) {
        if let Pace::Realtime { speed } = self.opts.pace {
            let gap = t.saturating_sub(self.last_t) as f64 / speed.max(0.001);
            if gap >= 1.0 {
                std::thread::sleep(Duration::from_millis(gap as u64));
            }
        }
        self.last_t = self.last_t.max(t);
    }

    /// The next non-empty line from the client, or `None` at end of input.
    /// A request answered beside the transcript (`aside`) is answered here
    /// and skipped, unless it is the one `expected`.
    fn read(&mut self, expected: Option<&str>) -> Result<Option<Value>, ReplayError> {
        loop {
            let mut line = String::new();
            if self.input.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            if line.trim().is_empty() {
                continue;
            }
            let got: Value = serde_json::from_str(&line)
                .unwrap_or_else(|_| Value::String(line.trim_end().to_owned()));
            let method = got.get("method").and_then(Value::as_str);
            if let (Some(m), Some(id)) = (method, got.get("id").filter(|id| !id.is_null()))
                && expected != Some(m)
                && let Some(result) = aside(m)
            {
                let reply = json!({"jsonrpc": "2.0", "id": id, "result": result});
                self.send(&reply)?;
                continue;
            }
            return Ok(Some(got));
        }
    }

    /// Answers an unexpected message with an error (when it has an id) and
    /// returns the failure.
    fn reject(&mut self, got: &Value, record: usize, expected: String) -> ReplayError {
        let summary = got
            .get("method")
            .and_then(Value::as_str)
            .map_or_else(|| canon::compact(got), |m| format!("request `{m}`"));
        let message = format!("ac-fixtures-replay: expected {expected}, got {summary}");
        if let Some(id) = got.get("id") {
            let _ = self.send(&json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32603, "message": message}}));
        }
        ReplayError::Unexpected {
            record,
            expected,
            got: canon::compact(got),
        }
    }
}

/// Plays one client's side of a transcript over `input` and `output`.
pub fn replay<R: BufRead, W: Write>(
    t: &Transcript,
    opts: &ReplayOptions,
    input: R,
    output: W,
) -> Result<ReplayEnd, ReplayError> {
    let client = match &opts.client {
        Some(c) => c.clone(),
        None => t.client_labels().into_iter().next().unwrap_or_default(),
    };
    if !t.header.clients.iter().any(|c| c.label == client) {
        return Err(ReplayError::NoClient(client));
    }
    if let Some(cut) = &opts.cut_at {
        let known = t
            .records
            .iter()
            .any(|r| matches!(r, Record::Mark(m) if m.client == client && m.name == *cut));
        if !known {
            return Err(ReplayError::NoMark {
                mark: cut.clone(),
                client,
            });
        }
    }
    let mut p = Player {
        input,
        output,
        opts,
        last_t: 0,
    };
    // Recorded request id (per connection) to the caller's id; `None` for
    // a request the replayer answers itself.
    let mut ids: HashMap<(u32, String), Option<Value>> = HashMap::new();
    let mut reinitialize = false;
    for (i, rec) in t.records.iter().enumerate() {
        let line = i + 2;
        match rec {
            Record::Mark(m) if m.client == client => {
                if opts.cut_at.as_deref() == Some(m.name.as_str()) {
                    p.output.flush()?;
                    return Ok(ReplayEnd::Cut(m.name.clone()));
                }
                match m.kind {
                    MarkKind::Disconnect => {
                        for s in ["disconnected", "connecting", "connected"] {
                            p.send(&bridge_status(s))?;
                        }
                        reinitialize = true;
                    }
                    MarkKind::Closed => {
                        p.send(&bridge_status("disconnected"))?;
                        return Ok(ReplayEnd::Closed(m.name.clone()));
                    }
                    MarkKind::Checkpoint => {}
                }
            }
            Record::Message(m) if m.client == client && m.dir == Direction::ToServer => {
                let method = m
                    .message
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let rid = m
                    .message
                    .get("id")
                    .map(Value::to_string)
                    .unwrap_or_default();
                if reinitialize && method == "initialize" {
                    reinitialize = false;
                    ids.insert((m.conn, rid), None);
                    continue;
                }
                let expected = format!("request `{method}`");
                let Some(got) = p.read(Some(method))? else {
                    return Err(ReplayError::ClientClosed {
                        record: line,
                        expected,
                    });
                };
                if got.get("method").and_then(Value::as_str) != Some(method)
                    || got.get("id").is_none_or(Value::is_null)
                {
                    return Err(p.reject(&got, line, expected));
                }
                ids.insert((m.conn, rid), got.get("id").cloned());
            }
            Record::Message(m) if m.client == client => {
                p.pace(m.t);
                let mut msg = m.message.clone();
                if let Some(rid) = msg.get("id").filter(|id| !id.is_null()) {
                    match ids.get(&(m.conn, rid.to_string())) {
                        Some(Some(caller)) => msg["id"] = caller.clone(),
                        Some(None) => continue,
                        None => {}
                    }
                }
                p.send(&msg)?;
            }
            _ => {}
        }
    }
    if opts.wait_for_eof
        && let Some(got) = p.read(None)?
    {
        return Err(p.reject(&got, 0, "nothing (the transcript has ended)".into()));
    }
    Ok(ReplayEnd::Finished)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn machine_list_and_workspace_status_are_answered_beside_the_transcript() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let t = crate::load(&dir, "interrupted_turn").unwrap();
        // The client's own requests, with `machine/list` and
        // `workspace/status` slipped in after its first one.
        let mut input = String::new();
        let mut n = 0;
        for (_, m) in t.messages() {
            if m.client == "a" && m.dir == Direction::ToServer && m.conn == 1 {
                input.push_str(&canon::compact(&m.message));
                input.push('\n');
                n += 1;
                if n == 1 {
                    input.push_str(r#"{"jsonrpc":"2.0","id":"m1","method":"machine/list"}"#);
                    input.push('\n');
                    input.push_str(
                        r#"{"jsonrpc":"2.0","id":"w1","method":"workspace/status","params":{"session_id":"ses_1"}}"#,
                    );
                    input.push('\n');
                }
            }
        }
        let opts = ReplayOptions {
            client: Some("a".into()),
            ..ReplayOptions::default()
        };
        let mut out = Vec::new();
        replay(&t, &opts, Cursor::new(input), &mut out).unwrap();
        let out: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let answer = |id: &str| out.iter().find(|m| m["id"] == id).cloned().unwrap();
        assert_eq!(answer("m1")["result"], json!({"machines": []}));
        assert_eq!(answer("w1")["result"], json!({"git": false}));
    }
}
