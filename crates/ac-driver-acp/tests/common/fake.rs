//! A scripted fake ACP agent, in process over a pair of byte pipes.
//!
//! It speaks raw JSON-RPC and parses everything the driver sends with the
//! `agent-client-protocol` v1 types, recording any shape it cannot read in
//! `Record::problems`, so the tests check the driver's wire format against
//! the crate. A prompt's first text block picks a script (see
//! [`Agent::script`]).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use ac_driver_acp::{AgentConnector, AgentHandle, AgentIo, Launch};
use ac_protocol::driver::DriverError;
use agent_client_protocol::v1::schema as acp;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Notify, mpsc, oneshot, watch};

/// How the fake agent behaves.
#[derive(Clone)]
pub struct FakeConfig {
    /// The `initialize` result.
    pub init: Value,
    /// Merged into the `session/new` (and resume/load) result.
    pub session: Value,
    /// `session/new` fails with `auth_required` until `authenticate`.
    pub auth_required: bool,
}

impl FakeConfig {
    /// An agent offering everything ACP v1 has.
    pub fn full() -> Self {
        Self {
            init: json!({
                "protocolVersion": 1,
                "agentCapabilities": {
                    "loadSession": true,
                    "promptCapabilities": {"image": true, "embeddedContext": true},
                    "mcpCapabilities": {"http": true},
                    "sessionCapabilities": {"resume": {}, "close": {}, "systemPrompt": {}}
                },
                "authMethods": [],
                "agentInfo": {"name": "fake", "version": "1.2.3"}
            }),
            session: json!({
                "configOptions": [
                    {"id": "model", "name": "Model", "category": "model", "type": "select",
                     "currentValue": "fast", "options": [{"value": "fast", "name": "Fast"}, {"value": "smart", "name": "Smart"}]},
                    {"id": "mode", "name": "Mode", "category": "mode", "type": "select",
                     "currentValue": "default", "options": [{"value": "default", "name": "Default"}, {"value": "plan", "name": "Plan"}]},
                    {"id": "verbose", "name": "Verbose", "type": "boolean", "currentValue": false}
                ]
            }),
            auth_required: false,
        }
    }

    /// An agent offering nothing optional: no load, no images, no config.
    pub fn minimal() -> Self {
        Self {
            init: json!({"protocolVersion": 1}),
            session: json!({}),
            auth_required: false,
        }
    }
}

/// What the agent saw, shared with the test.
#[derive(Default)]
pub struct Record {
    /// Every message received, in order.
    pub received: Vec<Value>,
    /// Messages that did not parse as the ACP type they should be.
    pub problems: Vec<String>,
    /// How many agents were started.
    pub started: usize,
    /// How many times the driver stopped an agent.
    pub killed: usize,
}

/// Starts a fresh fake agent for each connection.
#[derive(Clone)]
pub struct FakeConnector {
    pub config: FakeConfig,
    pub record: Arc<Mutex<Record>>,
}

impl FakeConnector {
    pub fn new(config: FakeConfig) -> Self {
        Self {
            config,
            record: Arc::default(),
        }
    }

    pub fn received(&self, method: &str) -> Vec<Value> {
        let r = self.record.lock().unwrap();
        r.received
            .iter()
            .filter(|m| m["method"] == method)
            .cloned()
            .collect()
    }

    pub fn problems(&self) -> Vec<String> {
        self.record.lock().unwrap().problems.clone()
    }
}

struct FakeHandle {
    stop: watch::Sender<bool>,
    dead: Arc<AtomicBool>,
    record: Arc<Mutex<Record>>,
}

impl AgentHandle for FakeHandle {
    fn kill(&self) {
        self.record.lock().unwrap().killed += 1;
        let _ = self.stop.send(true);
    }
    fn exit_status(&self) -> Option<String> {
        self.dead
            .load(Ordering::SeqCst)
            .then(|| "exit status: 1".to_owned())
    }
}

impl AgentConnector for FakeConnector {
    fn connect(&self, _launch: &Launch) -> Result<(AgentIo, Box<dyn AgentHandle>), DriverError> {
        let (drv_out, agent_in) = tokio::io::duplex(1 << 20);
        let (agent_out, drv_in) = tokio::io::duplex(1 << 20);
        let (stop_tx, stop_rx) = watch::channel(false);
        let dead = Arc::new(AtomicBool::new(false));
        self.record.lock().unwrap().started += 1;
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Option<String>>();
        let agent = Arc::new(Agent {
            config: self.config.clone(),
            record: self.record.clone(),
            out: out_tx,
            pending: Mutex::new(HashMap::new()),
            next: AtomicI64::new(1000),
            cancel: Notify::new(),
            cancelled: AtomicBool::new(false),
            authed: AtomicBool::new(false),
            options: Mutex::new(self.config.session["configOptions"].clone()),
            deaf: Notify::new(),
        });
        // Writer: a `None` line means "die now".
        let writer_dead = dead.clone();
        let mut writer_stop = stop_rx.clone();
        tokio::spawn(async move {
            let mut out = agent_out;
            loop {
                tokio::select! {
                    line = out_rx.recv() => match line {
                        Some(Some(l)) => {
                            if out.write_all(format!("{l}\n").as_bytes()).await.is_err() {
                                break;
                            }
                        }
                        _ => break,
                    },
                    _ = writer_stop.changed() => break,
                }
            }
            writer_dead.store(true, Ordering::SeqCst);
        });
        let mut reader_stop = stop_rx;
        tokio::spawn(async move {
            let mut lines = BufReader::new(agent_in).lines();
            let deaf = loop {
                tokio::select! {
                    line = lines.next_line() => match line {
                        Ok(Some(l)) => agent.clone().incoming(&l),
                        _ => break false,
                    },
                    _ = reader_stop.changed() => break false,
                    // Stop reading: the agent's stdin closes while its
                    // stdout stays open.
                    _ = agent.deaf.notified() => break true,
                }
            };
            if deaf {
                drop(lines);
                // Keep the agent (and so its output) alive until killed.
                let _ = reader_stop.changed().await;
            }
            drop(agent);
        });
        let io = AgentIo {
            writer: Box::new(drv_out),
            reader: Box::new(drv_in),
            stderr: None,
        };
        Ok((
            io,
            Box::new(FakeHandle {
                stop: stop_tx,
                dead,
                record: self.record.clone(),
            }),
        ))
    }
}

pub struct Agent {
    config: FakeConfig,
    record: Arc<Mutex<Record>>,
    out: mpsc::UnboundedSender<Option<String>>,
    pending: Mutex<HashMap<i64, oneshot::Sender<Value>>>,
    next: AtomicI64,
    cancel: Notify,
    cancelled: AtomicBool,
    authed: AtomicBool,
    options: Mutex<Value>,
    deaf: Notify,
}

impl Agent {
    fn send(&self, v: Value) {
        let _ = self.out.send(Some(v.to_string()));
    }

    pub fn send_raw(&self, v: Value) {
        self.send(v);
    }

    /// Closes the agent's input; its output stays open.
    pub fn stop_reading(&self) {
        self.deaf.notify_one();
    }

    fn die(&self) {
        let _ = self.out.send(None);
    }

    fn respond(&self, id: &Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn error(&self, id: &Value, code: i64, message: &str) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
    }

    pub fn update(&self, update: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "s1", "update": update}}));
    }

    /// Sends a request to the client and waits for its result (or error
    /// object).
    pub async fn call(&self, method: &str, params: Value) -> Value {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        rx.await.unwrap_or(Value::Null)
    }

    /// Records a problem when `v` does not parse as `T`.
    pub fn check<T: DeserializeOwned>(&self, what: &str, v: &Value) -> Option<T> {
        match serde_json::from_value::<T>(v.clone()) {
            Ok(t) => Some(t),
            Err(e) => {
                self.record
                    .lock()
                    .unwrap()
                    .problems
                    .push(format!("{what}: {e}: {v}"));
                None
            }
        }
    }

    fn incoming(self: Arc<Self>, line: &str) {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            self.record
                .lock()
                .unwrap()
                .problems
                .push(format!("not JSON: {line}"));
            return;
        };
        self.record.lock().unwrap().received.push(msg.clone());
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).map(str::to_owned);
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        match (method, id) {
            (None, Some(id)) => {
                let result = msg
                    .get("result")
                    .cloned()
                    .unwrap_or_else(|| json!({"error": msg["error"]}));
                if let Some(tx) = id
                    .as_i64()
                    .and_then(|n| self.pending.lock().unwrap().remove(&n))
                {
                    let _ = tx.send(result);
                }
            }
            (Some(m), None) if m == "session/cancel" => {
                self.check::<acp::CancelNotification>("session/cancel", &params);
                self.cancelled.store(true, Ordering::SeqCst);
                self.cancel.notify_waiters();
            }
            (Some(_), None) | (None, None) => {}
            (Some(m), Some(id)) => self.request(&m, &id, params),
        }
    }

    fn request(self: Arc<Self>, method: &str, id: &Value, params: Value) {
        match method {
            "initialize" => {
                self.check::<acp::InitializeRequest>("initialize", &params);
                self.respond(id, self.config.init.clone());
            }
            "authenticate" => {
                self.check::<acp::AuthenticateRequest>("authenticate", &params);
                self.authed.store(true, Ordering::SeqCst);
                self.respond(id, json!({}));
            }
            "session/new" | "session/resume" | "session/load" => {
                if self.config.auth_required && !self.authed.load(Ordering::SeqCst) {
                    self.error(id, -32000, "authentication required");
                    return;
                }
                match method {
                    "session/new" => drop(self.check::<acp::NewSessionRequest>(method, &params)),
                    "session/resume" => {
                        drop(self.check::<acp::ResumeSessionRequest>(method, &params))
                    }
                    _ => {
                        self.check::<acp::LoadSessionRequest>(method, &params);
                        // A replay the driver must drop.
                        self.update(json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "old"}}));
                        self.update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "old reply"}}));
                    }
                }
                let mut result = self.config.session.clone();
                if method == "session/new" {
                    result["sessionId"] = json!("s1");
                }
                self.respond(id, result);
                self.update(json!({"sessionUpdate": "available_commands_update",
                    "availableCommands": [{"name": "compact", "description": "Compact the context"}]}));
            }
            "session/set_config_option" => {
                if let Some(req) = self.check::<acp::SetSessionConfigOptionRequest>(method, &params)
                {
                    let mut opts = self.options.lock().unwrap();
                    if let Some(list) = opts.as_array_mut() {
                        for o in list.iter_mut() {
                            if o["id"] == req.config_id.to_string() {
                                o["currentValue"] = params["value"].clone();
                            }
                        }
                    }
                    let opts = opts.clone();
                    self.respond(id, json!({"configOptions": opts}));
                }
            }
            "session/set_mode" => {
                self.check::<acp::SetSessionModeRequest>(method, &params);
                self.respond(id, json!({}));
            }
            "session/close" => self.respond(id, json!({})),
            "session/prompt" => {
                let Some(req) = self.check::<acp::PromptRequest>(method, &params) else {
                    self.error(id, -32602, "bad prompt");
                    return;
                };
                let text = req
                    .prompt
                    .iter()
                    .find_map(|b| match b {
                        acp::ContentBlock::Text(t) => Some(t.text.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                self.cancelled.store(false, Ordering::SeqCst);
                let id = id.clone();
                tokio::spawn(async move {
                    if let Some(stop) = super::scripts::run(&self, &text).await {
                        self.respond(&id, json!({"stopReason": stop}));
                    } else {
                        self.die();
                    }
                });
            }
            other => self.error(id, -32601, &format!("unknown method {other}")),
        }
    }

    /// Waits until the client cancels the turn.
    pub async fn until_cancelled(&self) {
        loop {
            let notified = self.cancel.notified();
            if self.cancelled.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }
}
