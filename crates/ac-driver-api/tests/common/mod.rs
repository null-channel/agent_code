//! Shared helpers for the integration tests: open a mock session, drive it
//! and validate everything it sends.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::sync::Arc;
use std::time::Duration;

use ac_driver_api::conformance::{Validator, Violation};
use ac_driver_api::{Driver, DriverSession, MockDriver, NullHost};
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverEvent, OpenParams, Resolution};
use ac_protocol::model::ContentBlock;
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

pub fn open_params(settings: Value) -> OpenParams {
    let agent_settings: Map<String, Value> = match settings {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    OpenParams {
        agent_id: AgentId::from("test"),
        agent_settings,
        cwd: "/tmp".into(),
        resume: None,
        config: Default::default(),
        system_prompt: None,
        mcp_servers: vec![],
        project_trusted: false,
        title: None,
    }
}

pub struct Session {
    pub session: Option<Box<dyn DriverSession>>,
    pub rx: mpsc::Receiver<DriverEvent>,
    pub events: Vec<DriverEvent>,
    pub validator: Validator,
}

pub async fn open_with(driver: &MockDriver, params: OpenParams) -> Session {
    let (tx, rx) = mpsc::channel(1024);
    let session = driver
        .open(params, Arc::new(NullHost), tx)
        .await
        .expect("open");
    let caps = session.capabilities();
    let mut s = Session {
        session: Some(session),
        rx,
        events: Vec::new(),
        validator: Validator::new(Some(caps)),
    };
    let ready = s.next().await;
    assert!(matches!(ready, DriverEvent::Ready(_)), "{ready:?}");
    s
}

pub async fn open(settings: Value) -> Session {
    open_with(&MockDriver::new(), open_params(settings)).await
}

pub async fn open_default() -> Session {
    open(json!({})).await
}

pub fn text(t: &str) -> Vec<ContentBlock> {
    vec![ContentBlock::text(t)]
}

impl Session {
    pub fn s(&mut self) -> &mut Box<dyn DriverSession> {
        self.session.as_mut().expect("session open")
    }

    pub async fn next(&mut self) -> DriverEvent {
        let e = tokio::time::timeout(Duration::from_secs(600), self.rx.recv())
            .await
            .expect("timed out waiting for an event")
            .expect("channel closed");
        self.validator.event(&e);
        self.events.push(e.clone());
        e
    }

    pub async fn until(&mut self, pred: impl Fn(&DriverEvent) -> bool) -> DriverEvent {
        loop {
            let e = self.next().await;
            if pred(&e) {
                return e;
            }
        }
    }

    pub async fn start(&mut self, input: Vec<ContentBlock>) {
        self.validator.start_turn_called();
        self.s().start_turn(input).await.expect("start_turn");
    }

    /// Runs a turn to its end (turn_completed or fatal); returns its events.
    pub async fn turn(&mut self, prompt: &str) -> Vec<DriverEvent> {
        let from = self.events.len();
        self.start(text(prompt)).await;
        self.until(|e| matches!(e, DriverEvent::TurnCompleted(_) | DriverEvent::Fatal(_)))
            .await;
        self.events[from..].to_vec()
    }

    pub async fn resolve(&mut self, id: &str, r: Resolution) {
        self.validator.request_resolved(id);
        self.s().resolve_request(id, r).await.expect("resolve");
    }

    pub async fn close(&mut self) {
        if let Some(s) = self.session.take() {
            s.close().await.expect("close");
        }
        while let Ok(e) = self.rx.try_recv() {
            self.validator.event(&e);
            self.events.push(e);
        }
        self.validator.closed();
    }

    /// Closes and returns every violation.
    pub async fn violations(mut self) -> Vec<Violation> {
        self.close().await;
        self.validator.finish()
    }

    /// Closes and asserts no violations.
    pub async fn assert_valid(self) {
        let v = self.violations().await;
        assert!(v.is_empty(), "violations: {v:#?}");
    }
}

/// The concatenated text of every agent message completed in `events`.
pub fn messages(events: &[DriverEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::ItemCompleted(c) => match &c.item.body {
                ac_protocol::model::ItemBody::AgentMessage(m) => Some(m.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

pub fn turn_end(events: &[DriverEvent]) -> Option<ac_protocol::driver::TurnCompletedEvent> {
    events.iter().rev().find_map(|e| match e {
        DriverEvent::TurnCompleted(t) => Some(t.clone()),
        _ => None,
    })
}
