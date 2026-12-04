//! Shared helpers: the Node fixture driver, a host with short timeouts, and
//! a session wrapper that records and validates events.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ac_driver_api::conformance::Validator;
use ac_driver_api::{Driver, DriverSession, NullHost};
use ac_driver_ext::{ExtDriver, ExtDriverOptions};
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverEvent, OpenParams};
use ac_protocol::model::ContentBlock;
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

/// The fixture driver script.
pub fn fixture() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/driver.mjs")
        .to_string_lossy()
        .into_owned()
}

/// Fails the test, loudly, when Node is not available: these tests must
/// not pass silently without running.
pub fn require_node() {
    static CHECKED: OnceLock<Result<String, String>> = OnceLock::new();
    let r = CHECKED.get_or_init(|| {
        match std::process::Command::new("node").arg("--version").output() {
            Ok(out) if out.status.success() => {
                Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
            }
            Ok(out) => Err(format!("`node --version` exited with {}", out.status)),
            Err(e) => Err(format!("could not run `node`: {e}")),
        }
    });
    if let Err(e) = r {
        panic!(
            "ac-driver-ext's tests need Node.js (18 or newer) on PATH to run the fixture \
             driver at {}: {e}",
            fixture()
        );
    }
}

/// Options with timeouts short enough for tests.
pub fn options() -> ExtDriverOptions {
    ExtDriverOptions {
        initialize_timeout: Duration::from_secs(10),
        open_timeout: Duration::from_secs(10),
        probe_timeout: Duration::from_secs(10),
        request_timeout: Duration::from_secs(10),
        shutdown_grace: Duration::from_secs(2),
        idle_timeout: None,
        ..ExtDriverOptions::default()
    }
}

pub fn driver() -> ExtDriver {
    require_node();
    ExtDriver::with_options(options())
}

/// `command` running the fixture with extra flags.
pub fn command(flags: &[&str]) -> Value {
    let mut c = vec![json!("node"), json!(fixture())];
    c.extend(flags.iter().map(|f| json!(f)));
    Value::Array(c)
}

pub fn settings(flags: &[&str], extra: Value) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("command".into(), command(flags));
    if let Value::Object(extra) = extra {
        m.extend(extra);
    }
    m
}

pub fn open_params(settings: Map<String, Value>) -> OpenParams {
    OpenParams {
        agent_id: AgentId::from("fixture"),
        agent_settings: settings,
        cwd: std::env::temp_dir().to_string_lossy().into_owned(),
        resume: None,
        config: Default::default(),
        system_prompt: None,
        mcp_servers: vec![],
        project_trusted: false,
        // `tests/title.rs` sets it (through `open_with`).
        title: None,
    }
}

pub fn text(t: &str) -> Vec<ContentBlock> {
    vec![ContentBlock::text(t)]
}

/// An open session with its event channel.
pub struct Session {
    pub session: Option<Box<dyn DriverSession>>,
    pub rx: mpsc::Receiver<DriverEvent>,
    pub events: Vec<DriverEvent>,
    pub validator: Validator,
}

pub async fn open(driver: &ExtDriver, settings: Map<String, Value>) -> Session {
    open_with(driver, open_params(settings)).await
}

/// Opens a session with these parameters.
pub async fn open_with(driver: &ExtDriver, params: OpenParams) -> Session {
    let (tx, rx) = mpsc::channel(1024);
    let session = driver
        .open(params, Arc::new(NullHost), tx)
        .await
        .expect("open");
    let caps = session.capabilities();
    Session {
        session: Some(session),
        rx,
        events: Vec::new(),
        validator: Validator::new(Some(caps)),
    }
}

impl Session {
    pub fn s(&mut self) -> &mut Box<dyn DriverSession> {
        self.session.as_mut().expect("session open")
    }

    /// Calls `start_turn`, telling the validator.
    pub async fn start(&mut self, t: &str) -> Result<(), ac_protocol::driver::DriverError> {
        self.validator.start_turn_called();
        let r = self.s().start_turn(text(t)).await;
        if r.is_err() {
            self.validator.start_turn_failed();
        }
        r
    }

    /// The next event, failing after 10 s.
    pub async fn next(&mut self) -> DriverEvent {
        let e = tokio::time::timeout(Duration::from_secs(10), self.rx.recv())
            .await
            .expect("timed out waiting for an event")
            .expect("event channel closed");
        self.validator.event(&e);
        self.events.push(e.clone());
        e
    }

    /// Events until (and including) one matching `pred`.
    pub async fn until(&mut self, pred: impl Fn(&DriverEvent) -> bool) -> DriverEvent {
        loop {
            let e = self.next().await;
            if pred(&e) {
                return e;
            }
        }
    }

    /// Everything that arrives within `d`.
    pub async fn drain_for(&mut self, d: Duration) -> Vec<DriverEvent> {
        let mut out = Vec::new();
        let deadline = tokio::time::Instant::now() + d;
        while let Ok(Some(e)) = tokio::time::timeout_at(deadline, self.rx.recv()).await {
            self.validator.event(&e);
            self.events.push(e.clone());
            out.push(e);
        }
        out
    }

    pub fn fatal_count(&self) -> usize {
        self.events
            .iter()
            .filter(|e| matches!(e, DriverEvent::Fatal(_)))
            .count()
    }
}

/// The fixture's process id, from the `ready` event's config.
pub fn ready_pid(e: &DriverEvent) -> u64 {
    match e {
        DriverEvent::Ready(r) => match r.config.options.get("pid") {
            Some(ac_protocol::model::ConfigValue::Number(n)) => *n as u64,
            other => panic!("no pid in ready config: {other:?}"),
        },
        other => panic!("expected ready, got {other:?}"),
    }
}
