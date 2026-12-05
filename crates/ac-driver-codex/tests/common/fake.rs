//! A scripted fake `codex app-server` behind the driver's `Launcher` seam.
//!
//! HAND-WRITTEN, NOT RECORDED. It answers the requests the driver makes the
//! way the vendored schema (Codex CLI 0.173.0) and the app-server
//! documentation describe, and plays a turn from a hand-written transcript
//! in `tests/transcripts/` chosen by the prompt: input text
//! `transcript: <name>` plays `<name>.jsonl`; anything else plays `plain`.
//!
//! Transcript steps, one JSON object per line:
//!
//! - `{"comment": "..."}`: ignored.
//! - `{"send": <message>}`: sends the message; `$THREAD` and `$TURN` in it
//!   are replaced.
//! - `{"request": {"method": ..., "params": ...}}`: sends a server request
//!   and waits for the answer, then sends `serverRequest/resolved`.
//! - `{"usage": {"input": n, "cached": n, "output": n, "reasoning": n}}`:
//!   adds a model call to the thread's totals and sends
//!   `thread/tokenUsage/updated` with `total` and `last`.
//! - `{"await_interrupt": true}`: waits for `turn/interrupt`.
//! - `{"complete": {"status": ..., "error"?: ...}}`: ends the turn.
//! - `{"exit": true}`: the process "crashes": its stdout closes.
//!
//! A turn without `complete` ends `completed`. `turn/interrupt` at any wait
//! clears a pending request (`serverRequest/resolved`) and ends the turn
//! `interrupted`.
//!
//! A thread started with `ephemeral: true` is a title thread: its turns
//! play [`World::title_script`] whatever the input, and
//! [`World::refuse_title_thread`] makes starting one fail.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ac_driver_codex::{LaunchError, LaunchSpec, Launcher, Pipes};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::JoinHandle;

/// What every fake process shares: persisted threads, settings, and a log.
#[derive(Default)]
pub struct World {
    /// `account/read` result.
    pub account: Mutex<Value>,
    /// The `config` of a `config/read` result. Unset: the method is not
    /// known, as on a Codex from before it.
    pub config: Mutex<Option<Value>>,
    /// Thread id to its turn ids.
    pub threads: Mutex<HashMap<String, Vec<String>>>,
    /// Thread id to running token totals `[input, cached, output, reasoning]`.
    pub totals: Mutex<HashMap<String, [u64; 4]>>,
    /// Every request and notification the driver sent: `(method, params)`.
    pub received: Mutex<Vec<(String, Value)>>,
    /// Processes started.
    pub launches: AtomicU64,
    /// Processes stopped by dropping their guard.
    pub kills: AtomicU64,
    /// When set, launching fails with "not found".
    pub not_installed: Mutex<bool>,
    /// Every response the driver sent to a server request, whole.
    pub replies: Mutex<Vec<Value>>,
    /// Threads started with `ephemeral: true` (title threads).
    pub title_threads: Mutex<Vec<String>>,
    /// The transcript a title thread's turn plays (default `title`).
    pub title_script: Mutex<String>,
    /// When set, `thread/start` with `ephemeral: true` is refused.
    pub refuse_title_thread: Mutex<bool>,
    /// The stdout of the latest fake process, for [`World::inject`].
    latest: Mutex<Option<mpsc::UnboundedSender<Option<String>>>>,
    counter: AtomicU64,
}

impl World {
    pub fn new() -> Arc<Self> {
        let w = Self::default();
        *w.account.lock().unwrap() = json!({"account": {"type": "chatgpt", "email": null, "planType": "plus"},
                   "requiresOpenaiAuth": true});
        *w.title_script.lock().unwrap() = "title".into();
        Arc::new(w)
    }

    fn next(&self) -> u64 {
        self.counter.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Sends a message from the latest fake process, outside any
    /// transcript (for example a server request between turns).
    pub fn inject(&self, v: Value) {
        if let Some(tx) = self.latest.lock().unwrap().as_ref() {
            let _ = tx.send(Some(v.to_string()));
        }
    }

    /// The params of every received call of `method` for a session's own
    /// thread (title threads left out).
    pub fn calls(&self, method: &str) -> Vec<Value> {
        self.calls_where(method, false)
    }

    /// The params of every received call of `method` that starts or uses a
    /// title thread.
    pub fn title_calls(&self, method: &str) -> Vec<Value> {
        self.calls_where(method, true)
    }

    fn calls_where(&self, method: &str, title: bool) -> Vec<Value> {
        let titles = self.title_threads.lock().unwrap().clone();
        self.received
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == method)
            .filter(|(_, p)| {
                let ephemeral = p.get("ephemeral") == Some(&json!(true));
                let on_title_thread = p
                    .get("threadId")
                    .and_then(Value::as_str)
                    .is_some_and(|t| titles.iter().any(|x| x == t));
                (ephemeral || on_title_thread) == title
            })
            .map(|(_, p)| p.clone())
            .collect()
    }
}

/// A launcher whose processes are fakes sharing one [`World`].
#[derive(Clone)]
pub struct FakeLauncher {
    pub world: Arc<World>,
}

struct Guard {
    tasks: Vec<JoinHandle<()>>,
    world: Arc<World>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.world.kills.fetch_add(1, Ordering::SeqCst);
        for t in &self.tasks {
            t.abort();
        }
    }
}

#[async_trait]
impl Launcher for FakeLauncher {
    async fn launch(&self, spec: &LaunchSpec) -> Result<Pipes, LaunchError> {
        if *self.world.not_installed.lock().unwrap() {
            return Err(LaunchError::NotFound(spec.program.clone()));
        }
        self.world.launches.fetch_add(1, Ordering::SeqCst);
        let (client_in, fake_in) = tokio::io::duplex(1 << 16);
        let (fake_out, client_out) = tokio::io::duplex(1 << 16);
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Option<String>>();
        let writer = tokio::spawn(async move {
            let mut fake_out = fake_out;
            while let Some(Some(line)) = out_rx.recv().await {
                if fake_out
                    .write_all(format!("{line}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
            // `None` (an `exit` step) or no senders: stdout closes.
        });
        *self.world.latest.lock().unwrap() = Some(out_tx.clone());
        let server = Arc::new(Server {
            world: self.world.clone(),
            out: out_tx,
            pending: Mutex::default(),
            interrupt: Mutex::default(),
            next_id: AtomicU64::new(100),
        });
        let reader = tokio::spawn(server.run(fake_in));
        Ok(Pipes {
            stdin: Box::new(client_in),
            stdout: Box::new(client_out),
            guard: Box::new(Guard {
                tasks: vec![writer, reader],
                world: self.world.clone(),
            }),
        })
    }
}

struct Server {
    world: Arc<World>,
    out: mpsc::UnboundedSender<Option<String>>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    /// The running turn's interrupt signal, by thread.
    interrupt: Mutex<HashMap<String, Arc<Notify>>>,
    next_id: AtomicU64,
}

fn transcript(name: &str) -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/transcripts")
        .join(format!("{name}.jsonl"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{path:?}: {e}: {l}")))
        .collect()
}

impl Server {
    fn send(&self, v: Value) {
        let _ = self.out.send(Some(v.to_string()));
    }

    fn reply(&self, id: &Value, result: Value) {
        self.send(json!({"id": id, "result": result}));
    }

    fn error(&self, id: &Value, code: i64, message: &str) {
        self.send(json!({"id": id, "error": {"code": code, "message": message}}));
    }

    fn thread_response(&self, thread: &str) -> Value {
        json!({
            "thread": {"id": thread, "cliVersion": "0.173.0", "createdAt": 0, "cwd": "/w",
                       "ephemeral": false, "modelProvider": "openai", "preview": "",
                       "projectId": null, "sessionId": thread, "source": "appServer",
                       "status": {"type": "idle"}, "turns": [], "updatedAt": 0},
            "model": "gpt-5.5-codex", "modelProvider": "openai", "reasoningEffort": "medium",
            "approvalPolicy": "on-request", "approvalsReviewer": "user", "cwd": "/w",
            "sandbox": {"type": "workspaceWrite"}
        })
    }

    async fn run(self: Arc<Self>, input: tokio::io::DuplexStream) {
        let mut lines = BufReader::new(input).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let msg: Value = serde_json::from_str(&line).unwrap();
            assert!(
                msg.get("jsonrpc").is_none(),
                "the driver sent a jsonrpc member"
            );
            let method = msg.get("method").and_then(Value::as_str).map(str::to_owned);
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            let id = msg.get("id").cloned();
            match (method, id) {
                (None, Some(id)) => {
                    // A response to one of our server requests.
                    self.world.replies.lock().unwrap().push(msg.clone());
                    let id = id.as_u64().unwrap();
                    if let Some(tx) = self.pending.lock().unwrap().remove(&id) {
                        let _ = tx.send(msg.get("result").cloned().unwrap_or(Value::Null));
                    }
                }
                (Some(method), id) => {
                    self.world
                        .received
                        .lock()
                        .unwrap()
                        .push((method.clone(), params.clone()));
                    if let Some(id) = id {
                        self.clone().call(&method, params, id);
                    }
                }
                _ => {}
            }
        }
    }

    fn call(self: Arc<Self>, method: &str, p: Value, id: Value) {
        let w = &self.world;
        let thread = p
            .get("threadId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        match method {
            "initialize" => self.reply(
                &id,
                json!({"userAgent": "agentcode/0.173.0 (Fake OS; x86_64) test (agentcode; 0.1.0)",
                       "codexHome": "/fake/.codex", "platformFamily": "unix",
                       "platformOs": "linux"}),
            ),
            "account/read" => self.reply(&id, w.account.lock().unwrap().clone()),
            "model/list" => self.reply(&id, models(p.get("cursor"))),
            "config/read" => match w.config.lock().unwrap().clone() {
                Some(config) => self.reply(&id, json!({"config": config, "origins": {}})),
                None => self.error(&id, -32601, "method not found: config/read"),
            },
            "thread/start" => {
                let ephemeral = p.get("ephemeral") == Some(&json!(true));
                if ephemeral && *w.refuse_title_thread.lock().unwrap() {
                    return self.error(&id, -32600, "ephemeral threads are not allowed");
                }
                let t = format!("thr-{}", w.next());
                w.threads.lock().unwrap().insert(t.clone(), vec![]);
                if ephemeral {
                    w.title_threads.lock().unwrap().push(t.clone());
                }
                self.reply(&id, self.thread_response(&t));
            }
            "thread/resume" => {
                if w.threads.lock().unwrap().contains_key(&thread) {
                    self.reply(&id, self.thread_response(&thread));
                } else {
                    self.error(&id, -32600, "no rollout found for thread id");
                }
            }
            "thread/fork" => {
                let mut threads = w.threads.lock().unwrap();
                let Some(turns) = threads.get(&thread).cloned() else {
                    drop(threads);
                    return self.error(&id, -32600, "thread not found");
                };
                let kept = match p.get("lastTurnId").and_then(Value::as_str) {
                    Some(last) => match turns.iter().position(|t| t == last) {
                        Some(i) => turns[..=i].to_vec(),
                        None => {
                            drop(threads);
                            return self.error(&id, -32600, "turn not found");
                        }
                    },
                    None => turns,
                };
                let t = format!("thr-{}", w.next());
                threads.insert(t.clone(), kept);
                drop(threads);
                self.reply(&id, self.thread_response(&t));
            }
            "thread/revert" => {
                let before = p.get("beforeTurnId").and_then(Value::as_str).unwrap_or("");
                let mut threads = w.threads.lock().unwrap();
                let turns = threads.entry(thread.clone()).or_default();
                match turns.iter().position(|t| t == before) {
                    Some(i) => {
                        turns.truncate(i);
                        drop(threads);
                        self.reply(&id, json!({"thread": {"id": thread}}));
                    }
                    None => {
                        drop(threads);
                        self.error(&id, -32600, "turn not found in thread history");
                    }
                }
            }
            "thread/unsubscribe" => self.reply(&id, json!({})),
            "turn/start" => {
                let turn = format!("turn-{}", w.next());
                w.threads
                    .lock()
                    .unwrap()
                    .entry(thread.clone())
                    .or_default()
                    .push(turn.clone());
                let text = p
                    .pointer("/input/0/text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let name = if w.title_threads.lock().unwrap().contains(&thread) {
                    w.title_script.lock().unwrap().clone()
                } else {
                    text.strip_prefix("transcript: ")
                        .map(|s| s.split_whitespace().next().unwrap_or("plain").to_owned())
                        .unwrap_or_else(|| "plain".to_owned())
                };
                let notify = Arc::new(Notify::new());
                self.interrupt
                    .lock()
                    .unwrap()
                    .insert(thread.clone(), notify.clone());
                self.reply(
                    &id,
                    json!({"turn": {"id": turn, "items": [], "status": "inProgress"}}),
                );
                tokio::spawn(self.clone().play(thread, turn, name, notify));
            }
            "turn/steer" => self.reply(&id, json!({"turnId": p.get("expectedTurnId")})),
            "turn/interrupt" => {
                self.reply(&id, json!({}));
                if let Some(n) = self.interrupt.lock().unwrap().get(&thread) {
                    n.notify_one();
                }
            }
            _ => self.error(&id, -32601, &format!("method not found: {method}")),
        }
    }

    async fn play(
        self: Arc<Self>,
        thread: String,
        turn: String,
        name: String,
        interrupt: Arc<Notify>,
    ) {
        let fill = |v: &Value| -> Value {
            let s = v
                .to_string()
                .replace("$THREAD", &thread)
                .replace("$TURN", &turn);
            serde_json::from_str(&s).unwrap()
        };
        self.send(
            json!({"method": "turn/started", "params": {"threadId": thread,
            "turn": {"id": turn, "items": [], "status": "inProgress"}}}),
        );
        let finish = |status: &str, error: Value| {
            json!({"method": "turn/completed", "params": {"threadId": thread,
                "turn": {"id": turn, "items": [], "status": status, "error": error}}})
        };
        for step in transcript(&name) {
            if let Some(m) = step.get("send") {
                self.send(fill(m));
            } else if let Some(r) = step.get("request") {
                let rid = self.next_id.fetch_add(1, Ordering::SeqCst);
                let (tx, rx) = oneshot::channel();
                self.pending.lock().unwrap().insert(rid, tx);
                let mut msg = fill(r);
                msg["id"] = json!(rid);
                self.send(msg);
                let resolved = json!({"method": "serverRequest/resolved",
                    "params": {"threadId": thread, "requestId": rid}});
                tokio::select! {
                    answer = rx => {
                        let label = if self.world.title_threads.lock().unwrap().contains(&thread) {
                            "<title-response>"
                        } else {
                            "<response>"
                        };
                        self.world.received.lock().unwrap()
                            .push((label.into(), answer.unwrap_or(Value::Null)));
                        self.send(resolved);
                    }
                    () = interrupt.notified() => {
                        self.pending.lock().unwrap().remove(&rid);
                        self.send(resolved);
                        return self.send(finish("interrupted", Value::Null));
                    }
                }
            } else if let Some(u) = step.get("usage") {
                let g = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
                let last = [g("input"), g("cached"), g("output"), g("reasoning")];
                let total = {
                    let mut totals = self.world.totals.lock().unwrap();
                    let t = totals.entry(thread.clone()).or_default();
                    for (a, b) in t.iter_mut().zip(last) {
                        *a += b;
                    }
                    *t
                };
                let b = |x: [u64; 4]| {
                    json!({"inputTokens": x[0], "cachedInputTokens": x[1],
                    "outputTokens": x[2], "reasoningOutputTokens": x[3],
                    "totalTokens": x[0] + x[2]})
                };
                self.send(json!({"method": "thread/tokenUsage/updated", "params": {
                    "threadId": thread, "turnId": turn,
                    "tokenUsage": {"total": b(total), "last": b(last), "modelContextWindow": 200000}}}));
            } else if step.get("await_interrupt").is_some() {
                interrupt.notified().await;
                return self.send(finish("interrupted", Value::Null));
            } else if let Some(c) = step.get("complete") {
                let status = c
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("completed");
                return self.send(finish(
                    status,
                    c.get("error").cloned().unwrap_or(Value::Null),
                ));
            } else if step.get("exit").is_some() {
                let _ = self.out.send(None);
                return;
            }
        }
        self.send(finish("completed", Value::Null));
    }
}

/// Two pages of models, so the driver has to follow the cursor.
fn models(cursor: Option<&Value>) -> Value {
    let efforts = json!([
        {"reasoningEffort": "low", "description": "Fast"},
        {"reasoningEffort": "medium", "description": "Balanced"},
        {"reasoningEffort": "high", "description": "Thorough"}
    ]);
    let model = |id: &str, default: bool, hidden: bool| {
        json!({
            "id": id, "model": id, "displayName": id.to_uppercase(), "description": "A model.",
            "hidden": hidden, "isDefault": default, "defaultReasoningEffort": "medium",
            "supportedReasoningEfforts": efforts, "inputModalities": ["text", "image"],
            "someFutureField": {"x": 1}
        })
    };
    match cursor.and_then(Value::as_str) {
        None => json!({"data": [model("gpt-5.5-codex", true, false)], "nextCursor": "p2"}),
        Some(_) => json!({"data": [model("gpt-5.5-mini", false, false),
                                   model("internal-x", false, true)], "nextCursor": null}),
    }
}
