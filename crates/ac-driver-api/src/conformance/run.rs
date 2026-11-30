//! Suite configuration, reports, and [`Run`]: one session under test with
//! its event log.

use std::sync::Arc;
use std::time::Duration;

use ac_protocol::driver::{
    DriverError, DriverEvent, OpenParams, ReadyEvent, Resolution, TurnCompletedEvent,
};
use ac_protocol::model::{Capabilities, ContentBlock};
use tokio::sync::mpsc;

use super::validator::Validator;
use crate::driver::{Driver, DriverSession};
use crate::host::{DriverHost, NullHost};

/// What the suite can make the driver under test do.
#[derive(Clone)]
pub struct SuiteConfig {
    /// How to open a session (the suite sets `resume` itself).
    pub open: OpenParams,
    /// The host passed to `open`.
    pub host: Arc<dyn DriverHost>,
    /// Input for a turn that completes by itself, normally (not `error`).
    pub plain: Vec<ContentBlock>,
    /// Input for a turn that keeps running until interrupted. Needed for the
    /// interrupt, steer, overlap and close-during-turn cases.
    pub long: Option<Vec<ContentBlock>>,
    /// Input for a turn that opens a permission request, then completes once
    /// it is resolved (either way).
    pub permission: Option<Vec<ContentBlock>>,
    /// Input for a turn that opens a question request, then completes once
    /// it is answered or declined. Used when `questions` is declared.
    pub question: Option<Vec<ContentBlock>>,
    /// How long to wait for any expected event.
    pub timeout: Duration,
    /// Event channel capacity. The suite drains the channel only while it
    /// waits for events, so this must hold every event a session sends
    /// while a call is in flight.
    pub channel_capacity: usize,
}

impl std::fmt::Debug for SuiteConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SuiteConfig")
            .field("open", &self.open)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl SuiteConfig {
    /// A configuration with only the plain trigger, a [`NullHost`], a 10 s
    /// timeout and a 4096-event channel.
    pub fn new(open: OpenParams, plain: Vec<ContentBlock>) -> Self {
        Self {
            open,
            host: Arc::new(NullHost),
            plain,
            long: None,
            permission: None,
            question: None,
            timeout: Duration::from_secs(10),
            channel_capacity: 4096,
        }
    }
}

/// How one case went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Everything held.
    Passed,
    /// Not run, and why (a missing trigger or capability).
    Skipped(String),
    /// What went wrong, including every rule violation.
    Failed(Vec<String>),
}

/// One case of the suite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseReport {
    /// The case's name, for example `interrupt`.
    pub name: &'static str,
    /// How it went.
    pub outcome: Outcome,
}

/// The result of [`super::run_suite`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SuiteReport {
    /// Every case, in the order run.
    pub cases: Vec<CaseReport>,
}

impl SuiteReport {
    /// True when no case failed.
    pub fn is_ok(&self) -> bool {
        !self
            .cases
            .iter()
            .any(|c| matches!(c.outcome, Outcome::Failed(_)))
    }

    /// The outcome of the named case.
    pub fn case(&self, name: &str) -> Option<&Outcome> {
        self.cases
            .iter()
            .find(|c| c.name == name)
            .map(|c| &c.outcome)
    }

    /// Panics with every failure when a case failed. For tests.
    #[track_caller]
    pub fn assert_ok(&self) {
        if !self.is_ok() {
            panic!("driver conformance suite failed:\n{self}");
        }
    }
}

impl std::fmt::Display for SuiteReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for c in &self.cases {
            match &c.outcome {
                Outcome::Passed => writeln!(f, "  pass  {}", c.name)?,
                Outcome::Skipped(why) => writeln!(f, "  skip  {}: {why}", c.name)?,
                Outcome::Failed(msgs) => {
                    writeln!(f, "  FAIL  {}", c.name)?;
                    for m in msgs {
                        writeln!(f, "          {m}")?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// One entry of a session's log: an event, or a call the validator needs.
enum Entry {
    Event(Box<DriverEvent>),
    StartTurn,
    StartTurnFailed,
    Resolved(String),
    Closed,
}

/// One session under test.
pub(super) struct Run {
    pub session: Option<Box<dyn DriverSession>>,
    pub caps: Capabilities,
    pub ready: ReadyEvent,
    pub failures: Vec<String>,
    rx: mpsc::Receiver<DriverEvent>,
    log: Vec<Entry>,
    /// Index into `log` of the first entry no wait has looked at.
    cursor: usize,
    timeout: Duration,
}

impl Run {
    /// Opens a session; `Err` describes a failed open.
    pub async fn open(
        driver: &dyn Driver,
        cfg: &SuiteConfig,
        params: OpenParams,
    ) -> Result<Run, String> {
        let (tx, rx) = mpsc::channel(cfg.channel_capacity.max(1));
        let session = driver
            .open(params, cfg.host.clone(), tx)
            .await
            .map_err(|e| format!("open failed: {e}"))?;
        let mut run = Run {
            caps: session.capabilities(),
            session: Some(session),
            ready: ReadyEvent {
                resume_token: None,
                config: Default::default(),
                capabilities: None,
            },
            failures: Vec::new(),
            rx,
            log: Vec::new(),
            cursor: 0,
            timeout: cfg.timeout,
        };
        run.pump();
        let ready = match run.log.first() {
            Some(Entry::Event(e)) => match &**e {
                DriverEvent::Ready(r) => Some(r.clone()),
                _ => None,
            },
            _ => None,
        };
        match ready {
            Some(r) => {
                if r.capabilities.as_ref().is_some_and(|c| *c != run.caps) {
                    run.fail("`ready` capabilities differ from `capabilities()` after open");
                }
                run.ready = r;
            }
            None => run.fail("no `ready` event queued when `open` returned"),
        }
        Ok(run)
    }

    pub fn fail(&mut self, msg: impl Into<String>) {
        self.failures.push(msg.into());
    }

    /// Moves every queued event into the log.
    fn pump(&mut self) {
        while let Ok(e) = self.rx.try_recv() {
            self.log.push(Entry::Event(Box::new(e)));
        }
    }

    pub fn session(&mut self) -> Result<&mut Box<dyn DriverSession>, DriverError> {
        self.session
            .as_mut()
            .ok_or_else(|| DriverError::InvalidState {
                message: "session already closed".into(),
            })
    }

    /// Waits for the next event (after the last one waited for) matching
    /// `pred`.
    pub async fn wait_for(
        &mut self,
        what: &str,
        pred: impl Fn(&DriverEvent) -> bool,
    ) -> Option<DriverEvent> {
        let deadline = tokio::time::Instant::now() + self.timeout;
        loop {
            self.pump();
            while self.cursor < self.log.len() {
                let i = self.cursor;
                self.cursor += 1;
                let Entry::Event(e) = &self.log[i] else {
                    continue;
                };
                if pred(e) {
                    return Some((**e).clone());
                }
                if let DriverEvent::Fatal(f) = &**e {
                    let msg = format!("fatal while waiting for {what}: {}", f.error);
                    self.fail(msg);
                    return None;
                }
            }
            match tokio::time::timeout_at(deadline, self.rx.recv()).await {
                Ok(Some(e)) => self.log.push(Entry::Event(Box::new(e))),
                Ok(None) => {
                    self.fail(format!("event channel closed while waiting for {what}"));
                    return None;
                }
                Err(_) => {
                    self.fail(format!("timed out waiting for {what}"));
                    return None;
                }
            }
        }
    }

    /// Calls `start_turn`, recording it for the validator.
    pub async fn start(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.log.push(Entry::StartTurn);
        let r = self.session()?.start_turn(input).await;
        self.pump();
        if r.is_err() {
            self.log.push(Entry::StartTurnFailed);
        }
        r
    }

    /// Starts a turn and returns its id, recording a failure on error.
    pub async fn start_turn(&mut self, input: Vec<ContentBlock>, what: &str) -> Option<String> {
        if let Err(e) = self.start(input).await {
            self.fail(format!("start_turn ({what}) failed: {e}"));
            return None;
        }
        match self
            .wait_for("turn_started", |e| matches!(e, DriverEvent::TurnStarted(_)))
            .await
        {
            Some(DriverEvent::TurnStarted(t)) => Some(t.turn_id),
            _ => None,
        }
    }

    /// Waits for the running turn to complete.
    pub async fn turn_end(&mut self) -> Option<TurnCompletedEvent> {
        match self
            .wait_for("turn_completed", |e| {
                matches!(e, DriverEvent::TurnCompleted(_))
            })
            .await
        {
            Some(DriverEvent::TurnCompleted(t)) => Some(t),
            _ => None,
        }
    }

    /// Runs a whole turn that must end normally; returns its id.
    pub async fn plain_turn(&mut self, input: Vec<ContentBlock>) -> Option<String> {
        let id = self.start_turn(input, "plain").await?;
        let end = self.turn_end().await?;
        if end.stop_reason == ac_protocol::model::StopReason::Error {
            self.fail(format!("plain turn failed: {:?}", end.error));
        }
        Some(id)
    }

    /// Calls `resolve_request`, recording it for the validator.
    pub async fn resolve(&mut self, id: &str, r: Resolution) -> Result<(), DriverError> {
        self.log.push(Entry::Resolved(id.to_owned()));
        let result = self.session()?.resolve_request(id, r).await;
        self.pump();
        result
    }

    /// Closes the session, recording it for the validator.
    pub async fn close(&mut self) {
        let Some(session) = self.session.take() else {
            return;
        };
        let r = session.close().await;
        self.pump();
        self.log.push(Entry::Closed);
        if let Err(e) = r {
            self.fail(format!("close failed: {e}"));
        }
        // Anything arriving now came after `close` returned.
        tokio::task::yield_now().await;
        self.pump();
    }

    /// Closes if needed, validates the log and returns every failure.
    pub async fn finish(mut self) -> Vec<String> {
        self.close().await;
        let mut v = Validator::new(Some(self.caps.clone()));
        for entry in &self.log {
            match entry {
                Entry::Event(e) => v.event(e),
                Entry::StartTurn => v.start_turn_called(),
                Entry::StartTurnFailed => v.start_turn_failed(),
                Entry::Resolved(id) => v.request_resolved(id),
                Entry::Closed => v.closed(),
            }
        }
        let mut failures = self.failures;
        failures.extend(v.finish().into_iter().map(|v| v.to_string()));
        failures
    }
}

/// Checks that a result is `Unsupported` naming `capability`.
pub(super) fn expect_unsupported<T>(
    failures: &mut Vec<String>,
    what: &str,
    r: Result<T, DriverError>,
    capability: &str,
) {
    match r {
        Err(DriverError::Unsupported { capability: c }) if c == capability => {}
        Err(e) => failures.push(format!(
            "{what}: expected unsupported `{capability}`, got error {e}"
        )),
        Ok(_) => failures.push(format!(
            "{what}: expected unsupported `{capability}`, but it succeeded"
        )),
    }
}

/// Checks that a result is an error of the given code.
pub(super) fn expect_error<T>(
    failures: &mut Vec<String>,
    what: &str,
    r: Result<T, DriverError>,
    code: ac_protocol::driver::DriverErrorCode,
) {
    match r {
        Err(e) if e.code() == code => {}
        Err(e) => failures.push(format!("{what}: expected `{code}`, got {e}")),
        Ok(_) => failures.push(format!("{what}: expected `{code}`, but it succeeded")),
    }
}
