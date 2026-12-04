//! Test support: a scripted fake model provider, and a harness that opens
//! native sessions on it, collects their events and checks every sequence
//! with the conformance validator. No network: the provider answers from a
//! script.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ac_agent::{NativeDriver, NativeDriverConfig};
use ac_driver_api::conformance::Validator;
use ac_driver_api::{Driver, DriverSession, NullHost};
use ac_llm::{
    AssistantTurn, Catalog, ContentBlock, LlmError, Message, ModelInfo, ModelProvider,
    ModelRequest, ModelStream, ProviderKind, Registry, Role, StopReason, StreamEvent, ToolCall,
    Usage,
};
use ac_protocol::driver::{DriverEvent, DriverRequest, OpenParams, ResumeToken};
use ac_protocol::model::{Capabilities, ContentBlock as UserBlock, SessionConfig};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc;

pub const MODEL: &str = "fake/claude-opus-5-5";

/// What the fake answers to one request.
pub enum Reply {
    /// Stream these events (the last must be `Done`).
    Events(Vec<StreamEvent>),
    /// Start, write some text, then never finish.
    Hang,
    /// Fail before streaming.
    Fail(LlmError),
    /// Stream this.
    Stream(ModelStream),
}

pub type Script = Box<dyn FnMut(&ModelRequest) -> Reply + Send>;

/// A provider that answers from a script and records every request.
pub struct FakeProvider {
    script: Mutex<Script>,
    pub requests: Mutex<Vec<ModelRequest>>,
}

impl FakeProvider {
    pub fn new(script: impl FnMut(&ModelRequest) -> Reply + Send + 'static) -> Arc<Self> {
        Arc::new(Self {
            script: Mutex::new(Box::new(script)),
            requests: Mutex::new(Vec::new()),
        })
    }

    /// Answers with each reply in turn, then with "done".
    pub fn queue(replies: Vec<Reply>) -> Arc<Self> {
        let mut q: VecDeque<Reply> = replies.into();
        Self::new(move |_| q.pop_front().unwrap_or_else(|| text("done")))
    }

    pub fn requests(&self) -> Vec<ModelRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelProvider for FakeProvider {
    async fn models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        Ok(vec![
            ModelInfo {
                id: "claude-opus-5-5".into(),
                display_name: None,
                context_window: Some(200_000),
                max_output_tokens: Some(32_000),
            },
            ModelInfo {
                id: "small".into(),
                display_name: None,
                context_window: Some(8_000),
                max_output_tokens: Some(1_000),
            },
        ])
    }

    async fn stream(&self, req: ModelRequest) -> Result<ModelStream, LlmError> {
        self.requests.lock().unwrap().push(req.clone());
        let reply = (self.script.lock().unwrap())(&req);
        match reply {
            Reply::Fail(e) => Err(e),
            Reply::Stream(s) => Ok(s),
            Reply::Events(evs) => Ok(ModelStream::new(futures::stream::iter(
                evs.into_iter().map(Ok),
            ))),
            Reply::Hang => {
                let head = futures::stream::iter(vec![
                    Ok(StreamEvent::Start { model: None }),
                    Ok(StreamEvent::TextDelta {
                        text: "working".into(),
                    }),
                ]);
                Ok(ModelStream::new(futures::StreamExt::chain(
                    head,
                    futures::stream::pending(),
                )))
            }
        }
    }
}

pub fn usage(input: u64, output: u64) -> Usage {
    Usage {
        input_tokens: Some(input),
        output_tokens: Some(output),
        ..Default::default()
    }
}

/// A finished reply with the given content, stop reason and calls.
pub fn reply(
    text_part: Option<&str>,
    calls: Vec<(&str, &str, Value)>,
    stop: StopReason,
    u: Usage,
) -> Reply {
    let mut evs = vec![StreamEvent::Start { model: None }];
    let mut content = Vec::new();
    if let Some(t) = text_part {
        evs.push(StreamEvent::TextDelta { text: t.into() });
        content.push(ContentBlock::Text { text: t.into() });
    }
    let mut tool_calls = Vec::new();
    for (id, name, input) in calls {
        evs.push(StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        });
        let call = ToolCall {
            id: id.into(),
            name: name.into(),
            input: Ok(input.clone()),
        };
        evs.push(StreamEvent::ToolCallEnd { call: call.clone() });
        content.push(ContentBlock::ToolCall {
            id: id.into(),
            name: name.into(),
            input,
        });
        tool_calls.push(call);
    }
    evs.push(StreamEvent::Usage { usage: u });
    evs.push(StreamEvent::Done {
        turn: AssistantTurn {
            message: Message {
                role: Role::Assistant,
                content,
                native: None,
            },
            stop_reason: stop,
            usage: u,
            model: None,
            tool_calls,
        },
    });
    Reply::Events(evs)
}

pub fn text(t: &str) -> Reply {
    reply(Some(t), vec![], StopReason::EndTurn, usage(100, 10))
}

pub fn calls(calls: Vec<(&str, &str, Value)>) -> Reply {
    reply(None, calls, StopReason::ToolUse, usage(100, 10))
}

pub fn call(id: &str, name: &str, input: Value) -> Reply {
    calls(vec![(id, name, input)])
}

/// True when the request is the session's title request.
pub fn is_title_request(req: &ModelRequest) -> bool {
    req.system
        .as_deref()
        .is_some_and(|s| s.starts_with("Write a short title"))
}

/// The text of the last user message of a request (tool results aside).
pub fn last_user_text(req: &ModelRequest) -> String {
    req.messages
        .iter()
        .rev()
        .find(|m| m.role == Role::User)
        .map(|m| {
            m.content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// True when the request's last message carries tool results.
pub fn ends_with_results(req: &ModelRequest) -> bool {
    req.messages.last().is_some_and(|m| {
        m.content
            .iter()
            .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
    })
}

/// The tool results in the last message of a request: (call id, text,
/// is_error).
pub fn results(req: &ModelRequest) -> Vec<(String, String, bool)> {
    req.messages
        .last()
        .map(|m| {
            m.content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::ToolResult {
                        call_id,
                        content,
                        is_error,
                    } => Some((
                        call_id.clone(),
                        content
                            .iter()
                            .filter_map(|c| match c {
                                ac_llm::ToolResultContent::Text { text } => Some(text.clone()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                        *is_error,
                    )),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A test bed: a workspace, a state directory and a driver on a fake
/// provider.
pub struct Bed {
    pub work: tempfile::TempDir,
    pub state: tempfile::TempDir,
    pub provider: Arc<FakeProvider>,
    pub driver: NativeDriver,
}

pub fn registry(provider: Arc<FakeProvider>) -> Registry {
    let mut r = Registry::new();
    r.insert("fake".into(), ProviderKind::Anthropic, provider);
    r
}

impl Bed {
    pub fn new(provider: Arc<FakeProvider>) -> Self {
        Self::with_agents(provider, Vec::new())
    }

    pub fn with_agents(
        provider: Arc<FakeProvider>,
        agents: Vec<ac_agent::AgentDefinition>,
    ) -> Self {
        let work = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let driver = Self::driver(&provider, state.path(), agents);
        Self {
            work,
            state,
            provider,
            driver,
        }
    }

    /// Another driver instance on the same state directory (a restart).
    pub fn driver(
        provider: &Arc<FakeProvider>,
        state: &std::path::Path,
        agents: Vec<ac_agent::AgentDefinition>,
    ) -> NativeDriver {
        NativeDriver::new(NativeDriverConfig::new(
            registry(provider.clone()),
            Catalog::bundled().unwrap(),
            state.to_path_buf(),
            agents,
        ))
    }

    pub fn params(&self, settings: Value) -> OpenParams {
        let Value::Object(mut agent_settings) = settings else {
            panic!("settings must be an object");
        };
        // The title request runs beside the first turn and would take a
        // reply from scripts written for the turn alone: tests that want it
        // say `"titles": true` (see `tests/titles.rs`).
        agent_settings.entry("titles").or_insert(Value::Bool(false));
        OpenParams {
            agent_id: "native-test".into(),
            agent_settings,
            cwd: self.work.path().to_string_lossy().into_owned(),
            resume: None,
            config: SessionConfig {
                model: Some(MODEL.into()),
                ..Default::default()
            },
            system_prompt: None,
            mcp_servers: Vec::new(),
            project_trusted: false,
            // `tests/titles.rs` sets this to open a session with a title.
            title: None,
        }
    }

    pub async fn open(&self, settings: Value) -> S {
        S::open(&self.driver, self.params(settings)).await
    }

    pub async fn open_with(&self, params: OpenParams) -> S {
        S::open(&self.driver, params).await
    }

    pub fn write(&self, rel: &str, content: &str) {
        let p = self.work.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    pub fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.work.path().join(rel)).ok()
    }
}

/// One open session under test.
pub struct S {
    pub session: Option<Box<dyn DriverSession>>,
    pub rx: mpsc::Receiver<DriverEvent>,
    pub events: Vec<DriverEvent>,
    pub validator: Validator,
    pub caps: Capabilities,
    pub token: Option<ResumeToken>,
}

const WAIT: Duration = Duration::from_secs(10);

impl S {
    pub async fn open(driver: &dyn Driver, params: OpenParams) -> Self {
        Self::try_open(driver, params).await.unwrap()
    }

    pub async fn try_open(
        driver: &dyn Driver,
        params: OpenParams,
    ) -> Result<Self, ac_protocol::driver::DriverError> {
        let (tx, rx) = mpsc::channel(4096);
        let session = driver.open(params, Arc::new(NullHost), tx).await?;
        let caps = session.capabilities();
        let mut s = Self {
            session: Some(session),
            rx,
            events: Vec::new(),
            validator: Validator::new(Some(caps.clone())),
            caps,
            token: None,
        };
        let ready = s.next().await;
        let DriverEvent::Ready(r) = ready else {
            panic!("first event is not ready: {ready:?}");
        };
        s.token = r.resume_token;
        Ok(s)
    }

    pub fn session(&mut self) -> &mut Box<dyn DriverSession> {
        self.session.as_mut().unwrap()
    }

    pub async fn next(&mut self) -> DriverEvent {
        let e = tokio::time::timeout(WAIT, self.rx.recv())
            .await
            .expect("timed out waiting for an event")
            .expect("event channel closed");
        self.validator.event(&e);
        self.events.push(e.clone());
        e
    }

    pub async fn start(&mut self, prompt: &str) {
        self.start_blocks(vec![UserBlock::text(prompt)]).await;
    }

    pub async fn start_blocks(&mut self, blocks: Vec<UserBlock>) {
        self.validator.start_turn_called();
        self.session().start_turn(blocks).await.unwrap();
    }

    /// Waits for the running turn to end; returns its events.
    pub async fn turn_end(&mut self) -> Vec<DriverEvent> {
        let from = self.events.len();
        loop {
            if let DriverEvent::TurnCompleted(_) = self.next().await {
                return self.events[from..].to_vec();
            }
        }
    }

    pub async fn turn(&mut self, prompt: &str) -> Vec<DriverEvent> {
        self.start(prompt).await;
        self.turn_end().await
    }

    pub async fn wait_request(&mut self) -> DriverRequest {
        loop {
            if let DriverEvent::RequestOpened(r) = self.next().await {
                return r.request;
            }
        }
    }

    pub async fn wait_for(&mut self, f: impl Fn(&DriverEvent) -> bool) -> DriverEvent {
        loop {
            let e = self.next().await;
            if f(&e) {
                return e;
            }
        }
    }

    pub async fn resolve(&mut self, id: &str, res: ac_protocol::model::Resolution) {
        self.validator.request_resolved(id);
        self.session().resolve_request(id, res).await.unwrap();
    }

    /// Closes the session and asserts the whole sequence was valid.
    pub async fn finish(mut self) -> Vec<DriverEvent> {
        let session = self.session.take().unwrap();
        session.close().await.unwrap();
        while let Ok(e) = self.rx.try_recv() {
            self.validator.event(&e);
            self.events.push(e);
        }
        self.validator.closed();
        let v = self.validator.finish();
        assert!(
            v.is_empty(),
            "rule violations: {v:#?}\nevents: {:#?}",
            self.events
        );
        self.events
    }
}

pub fn completed_turn(events: &[DriverEvent]) -> &ac_protocol::driver::TurnCompletedEvent {
    events
        .iter()
        .find_map(|e| match e {
            DriverEvent::TurnCompleted(t) => Some(t),
            _ => None,
        })
        .expect("no turn_completed")
}

/// The completed tool call items of a sequence.
pub fn tool_items(events: &[DriverEvent]) -> Vec<ac_protocol::driver::DriverItem> {
    events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::ItemCompleted(i) => match &i.item.body {
                ac_protocol::model::ItemBody::ToolCall(_) => Some(i.item.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

pub fn json_text(v: Value) -> String {
    v.to_string()
}

pub fn settings() -> Value {
    json!({})
}
