//! Helpers shared by the integration tests: a driver on the fake
//! app-server, and a session handle that records and validates events.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

pub mod fake;

use std::sync::Arc;
use std::time::Duration;

use ac_driver_api::conformance::{Validator, Violation};
use ac_driver_api::{Driver, DriverSession, NullHost};
use ac_driver_codex::{CodexDriver, TitlePrices};
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverEvent, OpenParams, Resolution};
use ac_protocol::model::ContentBlock;
use serde_json::Map;
use tokio::sync::mpsc;

pub use fake::{FakeLauncher, World};

pub fn driver() -> (CodexDriver, Arc<World>) {
    let world = World::new();
    let launcher = FakeLauncher {
        world: world.clone(),
    };
    (CodexDriver::with_launcher(Arc::new(launcher)), world)
}

pub fn open_params() -> OpenParams {
    OpenParams {
        agent_id: AgentId::from("codex"),
        agent_settings: Map::new(),
        cwd: "/w".into(),
        resume: None,
        config: Default::default(),
        system_prompt: None,
        mcp_servers: vec![],
        project_trusted: false,
        // `tests/titles.rs` opens sessions with a title too.
        title: None,
    }
}

/// A driver on the fake app-server that prices title requests with
/// `prices`.
pub fn driver_with_prices(prices: TitlePrices) -> (CodexDriver, Arc<World>) {
    let (d, world) = driver();
    (d.with_title_prices(prices), world)
}

/// [`open_params`] with agent settings.
pub fn params_with(settings: serde_json::Value) -> OpenParams {
    let mut p = open_params();
    p.agent_settings = settings.as_object().cloned().unwrap_or_default();
    p
}

pub fn text(s: &str) -> Vec<ContentBlock> {
    vec![ContentBlock::text(s)]
}

pub struct Session {
    pub session: Option<Box<dyn DriverSession>>,
    pub rx: mpsc::Receiver<DriverEvent>,
    pub events: Vec<DriverEvent>,
    pub validator: Validator,
}

pub async fn open_with(driver: &CodexDriver, params: OpenParams) -> Session {
    let (tx, rx) = mpsc::channel(4096);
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

impl Session {
    pub fn s(&mut self) -> &mut Box<dyn DriverSession> {
        self.session.as_mut().expect("session open")
    }

    pub async fn next(&mut self) -> DriverEvent {
        let e = tokio::time::timeout(Duration::from_secs(10), self.rx.recv())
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
            let done = pred(&e);
            out.push(e);
            if done {
                return out;
            }
        }
    }

    /// Runs a whole turn, declining every request it opens.
    pub async fn turn(&mut self, input: Vec<ContentBlock>) -> Vec<DriverEvent> {
        self.validator.start_turn_called();
        self.s().start_turn(input).await.expect("start_turn");
        let mut out = Vec::new();
        loop {
            let e = self.next().await;
            out.push(e.clone());
            match e {
                DriverEvent::TurnCompleted(_) => return out,
                DriverEvent::RequestOpened(r) => {
                    self.resolve(&r.request.id, Resolution::Declined(Default::default()))
                        .await;
                }
                _ => {}
            }
        }
    }

    pub async fn resolve(&mut self, id: &str, r: Resolution) {
        self.validator.request_resolved(id);
        self.s().resolve_request(id, r).await.expect("resolve");
    }

    /// Closes and returns every violation of the whole session.
    pub async fn finish(mut self) -> Vec<Violation> {
        if let Some(s) = self.session.take() {
            s.close().await.expect("close");
        }
        while let Ok(e) = self.rx.try_recv() {
            self.validator.event(&e);
        }
        self.validator.closed();
        self.validator.finish()
    }
}
