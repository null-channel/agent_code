//! Telemetry on `ac-telemetry` (metrics.md section 2): the `telemetry/*`
//! methods, and an [`Observer`] that feeds its counters.
//!
//! The observer is called inline by actors and connections, so it only
//! puts a [`Counter`] on a bounded queue; one task adds them to the store.
//! While telemetry is off nothing is queued.

use std::sync::Arc;

use ac_protocol::methods::{
    TelemetryLogParams, TelemetryLogResult, TelemetryPreviewResult, TelemetryStatusResult,
};
use ac_protocol::model::{ClientKind, TurnStatus};
use ac_protocol::{DriverKind, ErrorObject};
use ac_telemetry::{Counter, ErrorClass, Feature, Telemetry};
use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{Observer, TelemetryService};

/// How many counts may wait for the counting task before more are dropped.
const QUEUE: usize = 1024;

fn internal(e: ac_telemetry::Error) -> ErrorObject {
    ErrorObject::internal(format!("telemetry: {e}"))
}

/// Wraps [`Telemetry`] for the `telemetry/*` methods.
#[derive(Debug, Clone)]
pub struct TelemetryMethods(pub Telemetry);

#[async_trait]
impl TelemetryService for TelemetryMethods {
    async fn status(&self) -> Result<TelemetryStatusResult, ErrorObject> {
        self.0.status().await.map_err(internal)
    }

    async fn preview(&self) -> Result<TelemetryPreviewResult, ErrorObject> {
        self.0.preview().await.map_err(internal)
    }

    async fn log(&self, params: TelemetryLogParams) -> Result<TelemetryLogResult, ErrorObject> {
        self.0.log(params).await.map_err(internal)
    }

    async fn set(&self, enabled: bool) -> Result<TelemetryStatusResult, ErrorObject> {
        self.0.set(enabled).await.map_err(internal)
    }

    async fn reset_id(&self) -> Result<TelemetryStatusResult, ErrorObject> {
        self.0.reset_id().await.map_err(internal)
    }
}

/// An [`Observer`] that counts into [`Telemetry`]. Only counts by category
/// ever reach it; see [`Counter`].
pub struct TelemetryObserver {
    telemetry: Telemetry,
    tx: mpsc::Sender<Counter>,
}

impl std::fmt::Debug for TelemetryObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelemetryObserver").finish_non_exhaustive()
    }
}

impl TelemetryObserver {
    /// The observer and the task that writes its counts (abort it, or drop
    /// every observer, to stop it). Must be called inside a Tokio runtime.
    pub fn spawn(telemetry: Telemetry) -> (Arc<Self>, JoinHandle<()>) {
        let (tx, mut rx) = mpsc::channel::<Counter>(QUEUE);
        let t = telemetry.clone();
        let task = tokio::spawn(async move {
            while let Some(c) = rx.recv().await {
                t.increment(c).await;
            }
        });
        (Arc::new(Self { telemetry, tx }), task)
    }

    fn count(&self, c: Counter) {
        if !self.telemetry.is_enabled() {
            return;
        }
        if self.tx.try_send(c).is_err() {
            tracing::debug!("telemetry count dropped: the queue is full");
        }
    }
}

impl Observer for TelemetryObserver {
    fn session_started(&self, driver: &DriverKind) {
        self.count(Counter::session_started(driver));
    }

    fn turn_finished(&self, driver: &DriverKind, status: &TurnStatus) {
        match status {
            TurnStatus::Completed => self.count(Counter::turn_completed(driver)),
            TurnStatus::Failed => self.count(Counter::turn_failed(driver)),
            _ => {}
        }
    }

    fn client_connected(&self, kind: &ClientKind) {
        self.count(Counter::client_connected(kind));
    }

    fn remote_client(&self) {
        self.count(Counter::Feature(Feature::RemoteClients));
    }

    fn revert(&self, _driver: &DriverKind, _conversation_rewound: bool) {
        self.count(Counter::Feature(Feature::Reverts));
    }

    fn fork(&self, _driver: &DriverKind) {
        self.count(Counter::Feature(Feature::Forks));
    }

    fn worktree_session(&self, _driver: &DriverKind) {
        self.count(Counter::Feature(Feature::WorktreeSessions));
    }

    fn sync_lost(&self) {
        self.count(Counter::Error(ErrorClass::SyncLost));
    }

    fn driver_crash(&self, _driver: &DriverKind) {
        self.count(Counter::Error(ErrorClass::DriverCrash));
    }

    fn db_busy(&self) {
        self.count(Counter::Error(ErrorClass::DbBusy));
    }
}
