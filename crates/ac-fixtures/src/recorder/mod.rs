//! The recorder: runs the real server (`ac_server::testing::TestServer`,
//! the mock driver and an in-memory store) on a paused Tokio clock, drives
//! it through [`RecClient`]s and logs every message in both directions.
//!
//! Everything runs on one current-thread runtime with a paused clock, so
//! mock scripts take virtual time and the order of messages is the same on
//! every run. The log is normalised when the recording finishes (see
//! [`crate::normalize`]).

mod client;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ac_protocol::{ErrorObject, Timestamp};
use ac_server::testing::{FakeWorkspace, TestServer};
use ac_server::{Clock, Limits, PeerInfo};
use tokio::time::Instant;

pub use client::RecClient;

use crate::format::{ClientLabel, Header, Record};
use crate::normalize::{BASE_UNIX_MILLIS, Normalizer};
use crate::{FORMAT_VERSION, Transcript};

/// How long any wait lasts. Under the paused clock it fires only when
/// nothing else can happen, which means the scenario is wrong.
const WAIT: Duration = Duration::from_secs(3600);

/// How long a wait must also have lasted in real time before it fails. Under
/// the paused clock the runtime's own wait can pass while a store thread is
/// still working.
const REAL_WAIT: Duration = Duration::from_secs(20);
/// How long [`RecClient::settle`] lets the server run: long enough for
/// every pending store write and event to land, much shorter than the
/// scripts' step pause.
const SETTLE: Duration = Duration::from_millis(1);

/// The mock driver namespace every recording uses.
pub const MOCK_NAMESPACE: &str = "fixture";
/// The project root every recording uses.
pub const PROJECT_ROOT: &str = "/home/user/project";

/// Why a recording failed.
#[derive(Debug, thiserror::Error)]
pub enum FixtureError {
    /// The server answered a call with an error the scenario did not expect.
    #[error("`{method}` failed: {error}")]
    Rpc {
        /// The method called.
        method: String,
        /// The error.
        error: ErrorObject,
    },
    /// The connection closed while waiting.
    #[error("the connection closed while waiting for {0}")]
    Closed(String),
    /// Nothing arrived in virtual time.
    #[error("timed out waiting for {0}")]
    Timeout(String),
    /// A message did not decode.
    #[error("cannot decode: {0}")]
    Decode(String),
    /// The scenario saw something it did not expect.
    #[error("unexpected: {0}")]
    Unexpected(String),
    /// The test server did not start.
    #[error("server: {0}")]
    Server(String),
    /// Reading or writing files.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// A clock fixed at the normalised base time, for token and pairing code
/// timestamps.
#[derive(Debug, Clone, Copy, Default)]
pub struct FixedClock;

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_unix_millis(BASE_UNIX_MILLIS).unwrap_or_else(Timestamp::now)
    }
}

/// What the server of a scenario is built with.
#[derive(Debug, Clone, Default)]
pub struct ServerSetup {
    /// Replaces the default limits (for the slow-consumer scenario).
    pub limits: Option<Limits>,
    /// Gives the server an in-memory workspace with checkpoints.
    pub workspace: bool,
}

struct Log {
    records: Vec<Record>,
    clients: Vec<ClientLabel>,
    start: Instant,
}

impl Log {
    fn t(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// A scenario's server and the shared log.
pub struct Recorder {
    /// The server under test.
    pub server: TestServer,
    /// The in-memory workspace, when the setup asked for one.
    pub workspace: Option<Arc<FakeWorkspace>>,
    log: Rc<RefCell<Log>>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder").finish_non_exhaustive()
    }
}

impl Recorder {
    /// Starts a server for one scenario.
    pub async fn start(setup: &ServerSetup) -> Result<Self, FixtureError> {
        let mut b = TestServer::builder()
            .mock_namespace(MOCK_NAMESPACE)
            .mock_agent(
                ac_server::testing::MOCK_AGENT,
                crate::pacing::mock_settings(),
            )
            .project_root(PROJECT_ROOT)
            .clock(Arc::new(FixedClock));
        if let Some(l) = &setup.limits {
            b = b.limits(l.clone());
        }
        let workspace = setup.workspace.then(FakeWorkspace::new);
        if let Some(w) = &workspace {
            b = b.workspace(w.clone());
        }
        let server = b
            .start()
            .await
            .map_err(|e| FixtureError::Server(e.to_string()))?;
        Ok(Self {
            server,
            workspace,
            log: Rc::new(RefCell::new(Log {
                records: Vec::new(),
                clients: Vec::new(),
                start: Instant::now(),
            })),
        })
    }

    /// The project's id, as the server issued it.
    pub fn project_id(&self) -> String {
        self.server.project.id.to_string()
    }

    /// A trusted local client that has sent `initialize`.
    pub async fn client(
        &self,
        label: &str,
        name: &str,
        kind: &str,
    ) -> Result<RecClient, FixtureError> {
        let mut c = self.raw_client(label, name, kind, PeerInfo::trusted_local());
        c.initialize().await?;
        Ok(c)
    }

    /// A client that has not sent `initialize`, on a peer of your choice.
    pub fn raw_client(&self, label: &str, name: &str, kind: &str, peer: PeerInfo) -> RecClient {
        self.log.borrow_mut().clients.push(ClientLabel {
            label: label.to_owned(),
            name: name.to_owned(),
            kind: kind.to_owned(),
        });
        RecClient::new(
            ClientLabel {
                label: label.to_owned(),
                name: name.to_owned(),
                kind: kind.to_owned(),
            },
            peer,
            self.server.server.clone(),
            self.log.clone(),
        )
    }

    /// Runs a store call on the blocking pool, so the paused clock does not
    /// advance while it runs.
    pub async fn store<T, F, Fut>(&self, f: F) -> Result<T, FixtureError>
    where
        F: FnOnce(ac_store::Store) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, ac_store::Error>>,
        T: Send + 'static,
    {
        let store = self.server.server.store().clone();
        tokio::task::spawn_blocking(move || futures::executor::block_on(f(store)))
            .await
            .map_err(|e| FixtureError::Server(e.to_string()))?
            .map_err(|e| FixtureError::Server(e.to_string()))
    }

    /// Ends the recording: shuts the server down and normalises the log.
    pub async fn finish(self, header: HeaderInfo) -> Transcript {
        self.server.server.shutdown().await;
        let log = self.log.borrow();
        let mut n = Normalizer::new();
        let records = crate::normalize::interrupt_answers_first(log.records.clone())
            .into_iter()
            .map(|mut r| {
                if let Record::Message(m) = &mut r {
                    n.message(&mut m.message);
                }
                r
            })
            .collect();
        Transcript {
            header: Header {
                format: FORMAT_VERSION,
                scenario: header.scenario,
                description: header.description,
                script: header.script,
                scripts: header.scripts,
                clients: log.clients.clone(),
            },
            records,
        }
    }
}

/// The scenario facts that go into the header.
#[derive(Debug, Clone)]
pub struct HeaderInfo {
    /// Scenario name.
    pub scenario: String,
    /// One line.
    pub description: String,
    /// The main script.
    pub script: String,
    /// Every script used.
    pub scripts: Vec<String>,
}
