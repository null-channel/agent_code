//! Shared helpers: the fake agent, opening sessions, collecting and
//! validating events.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

pub mod fake;
pub mod scripts;

use std::sync::Arc;
use std::time::Duration;

use ac_driver_acp::AcpDriver;
use ac_driver_api::conformance::{Validator, Violation};
use ac_driver_api::{Driver, DriverHost, DriverSession, NullHost};
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverEvent, OpenParams, Resolution};
use ac_protocol::model::ContentBlock;
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

pub use fake::{FakeConfig, FakeConnector};

pub fn text(s: &str) -> Vec<ContentBlock> {
    vec![ContentBlock::text(s)]
}

pub fn open_params(cwd: &str) -> OpenParams {
    let settings: Map<String, Value> = json!({"command": ["fake-agent"], "cancel_grace_secs": 5})
        .as_object()
        .cloned()
        .unwrap();
    OpenParams {
        agent_id: AgentId::from("fake"),
        agent_settings: settings,
        cwd: cwd.into(),
        resume: None,
        config: Default::default(),
        system_prompt: None,
        mcp_servers: vec![],
        project_trusted: false,
        // P4: tests of the driver naming a session (or not, when
        // a title is given) set this.
        title: None,
    }
}

pub fn driver(c: &FakeConnector) -> AcpDriver {
    AcpDriver::with_connector(Arc::new(c.clone()))
}

/// One session under test, with every event it sent.
pub struct Session {
    pub session: Option<Box<dyn DriverSession>>,
    pub rx: mpsc::Receiver<DriverEvent>,
    pub events: Vec<DriverEvent>,
    pub validator: Validator,
}

pub async fn open_with(
    c: &FakeConnector,
    params: OpenParams,
    host: Arc<dyn DriverHost>,
) -> Session {
    let (tx, rx) = mpsc::channel(4096);
    let session = driver(c).open(params, host, tx).await.expect("open");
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

pub async fn open(c: &FakeConnector) -> Session {
    open_with(c, open_params("/tmp"), Arc::new(NullHost)).await
}

impl Session {
    pub fn s(&mut self) -> &mut Box<dyn DriverSession> {
        self.session.as_mut().unwrap()
    }

    /// The next event (5 s timeout), validated.
    pub async fn next(&mut self) -> DriverEvent {
        let e = tokio::time::timeout(Duration::from_secs(5), self.rx.recv())
            .await
            .expect("timed out waiting for an event")
            .expect("event channel closed");
        self.validator.event(&e);
        self.events.push(e.clone());
        e
    }

    /// Events up to and including the first matching one.
    pub async fn until(&mut self, pred: impl Fn(&DriverEvent) -> bool) -> Vec<DriverEvent> {
        let mut out = Vec::new();
        loop {
            let e = self.next().await;
            let stop = pred(&e);
            out.push(e);
            if stop {
                return out;
            }
        }
    }

    pub async fn turn(&mut self, input: &str) -> Vec<DriverEvent> {
        self.validator.start_turn_called();
        self.s().start_turn(text(input)).await.expect("start_turn");
        self.until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
            .await
    }

    pub async fn start(&mut self, input: &str) {
        self.validator.start_turn_called();
        self.s().start_turn(text(input)).await.expect("start_turn");
    }

    pub async fn resolve(&mut self, id: &str, r: Resolution) {
        self.validator.request_resolved(id);
        self.s().resolve_request(id, r).await.expect("resolve");
    }

    /// Closes, drains what is left and returns every rule violation.
    pub async fn finish(mut self) -> Vec<Violation> {
        if let Some(s) = self.session.take() {
            s.close().await.expect("close");
        }
        while let Ok(e) = self.rx.try_recv() {
            self.validator.event(&e);
        }
        self.validator.closed();
        tokio::time::sleep(Duration::from_millis(50)).await;
        while let Ok(e) = self.rx.try_recv() {
            self.validator.event(&e);
        }
        self.validator.finish()
    }
}

/// The text of every agent message completed in these events.
pub fn messages(events: &[DriverEvent]) -> Vec<String> {
    use ac_protocol::model::ItemBody;
    events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::ItemCompleted(c) => match &c.item.body {
                ItemBody::AgentMessage(m) => Some(m.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}
