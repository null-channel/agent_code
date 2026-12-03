//! Seams for the services wired in later (A1): workspace, cost estimates,
//! telemetry, an observer for what telemetry counts, and the clock.
//!
//! Each is a trait with a default implementation, so a server built with
//! [`Services::default`] is complete and testable now.

pub mod workspace;

use std::sync::Arc;

use ac_protocol::methods::{
    TelemetryLogParams, TelemetryLogResult, TelemetryPreviewResult, TelemetryStatusResult,
};
use ac_protocol::model::{ClientKind, Cost, TurnStatus, Usage};
use ac_protocol::{DriverKind, ErrorObject, Timestamp};
use async_trait::async_trait;

pub use workspace::{NoWorkspace, WorkspaceCtx, WorkspaceError, WorkspaceService};

/// Estimates what a turn cost when the agent reports no cost
/// (metrics.md section 1.2). `ac-usage` implements it from the model
/// catalog.
pub trait CostEstimator: Send + Sync {
    /// The estimated cost of `usage` on `model`, with source `estimated`.
    /// `None` when it cannot be estimated (shown as a dash, never zero).
    fn estimate(&self, model: Option<&str>, usage: &Usage) -> Option<Cost>;
}

/// The default estimator: no estimates.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoCostEstimates;

impl CostEstimator for NoCostEstimates {
    fn estimate(&self, _model: Option<&str>, _usage: &Usage) -> Option<Cost> {
        None
    }
}

/// The service behind the `telemetry/*` methods (metrics.md section 2).
/// `ac-telemetry` implements it.
#[async_trait]
pub trait TelemetryService: Send + Sync {
    /// `telemetry/status`.
    async fn status(&self) -> Result<TelemetryStatusResult, ErrorObject>;
    /// `telemetry/preview`.
    async fn preview(&self) -> Result<TelemetryPreviewResult, ErrorObject>;
    /// `telemetry/log`.
    async fn log(&self, params: TelemetryLogParams) -> Result<TelemetryLogResult, ErrorObject>;
    /// `telemetry/set`.
    async fn set(&self, enabled: bool) -> Result<TelemetryStatusResult, ErrorObject>;
    /// `telemetry/reset_id`.
    async fn reset_id(&self) -> Result<TelemetryStatusResult, ErrorObject>;
}

/// The default telemetry service: off, and unavailable in this build.
#[derive(Debug, Clone, Copy, Default)]
pub struct TelemetryOff;

const TELEMETRY: &str = "telemetry";

#[async_trait]
impl TelemetryService for TelemetryOff {
    async fn status(&self) -> Result<TelemetryStatusResult, ErrorObject> {
        Ok(TelemetryStatusResult {
            enabled: false,
            reason: "telemetry is not available in this build".to_owned(),
            endpoint: None,
            last_report_at: None,
            detail: None,
        })
    }

    async fn preview(&self) -> Result<TelemetryPreviewResult, ErrorObject> {
        Err(ErrorObject::unsupported(TELEMETRY))
    }

    async fn log(&self, _params: TelemetryLogParams) -> Result<TelemetryLogResult, ErrorObject> {
        Ok(TelemetryLogResult {
            items: Vec::new(),
            next_cursor: None,
        })
    }

    async fn set(&self, _enabled: bool) -> Result<TelemetryStatusResult, ErrorObject> {
        Err(ErrorObject::unsupported(TELEMETRY))
    }

    async fn reset_id(&self) -> Result<TelemetryStatusResult, ErrorObject> {
        Err(ErrorObject::unsupported(TELEMETRY))
    }
}

/// Typed callbacks for what telemetry counts (metrics.md section 2). The
/// arguments are counts by category only: no ids, paths or text. Every
/// method defaults to doing nothing. Called inline: keep them cheap.
pub trait Observer: Send + Sync {
    /// A session was created (including by a fork).
    fn session_started(&self, driver: &DriverKind) {
        let _ = driver;
    }
    /// A turn ended: `completed`, `interrupted` or `failed`.
    fn turn_finished(&self, driver: &DriverKind, status: &TurnStatus) {
        let _ = (driver, status);
    }
    /// A client finished `initialize`.
    fn client_connected(&self, kind: &ClientKind) {
        let _ = kind;
    }
    /// A `workspace/revert` succeeded.
    fn revert(&self, driver: &DriverKind, conversation_rewound: bool) {
        let _ = (driver, conversation_rewound);
    }
    /// A `session/fork` succeeded.
    fn fork(&self, driver: &DriverKind) {
        let _ = driver;
    }
    /// A session was created in a git worktree.
    fn worktree_session(&self, driver: &DriverKind) {
        let _ = driver;
    }
    /// A connection fell behind and got `sync.lost`.
    fn sync_lost(&self) {}
    /// A driver session died (`fatal`, or a call timed out).
    fn driver_crash(&self, driver: &DriverKind) {
        let _ = driver;
    }
}

/// The default observer: does nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopObserver;

impl Observer for NoopObserver {}

/// Wall-clock time for timestamps and expiry checks (tokens, pairing
/// codes). Durations are measured with Tokio's clock instead.
pub trait Clock: Send + Sync {
    /// Now.
    fn now(&self) -> Timestamp;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// The services a server uses. Every member has a default.
#[derive(Clone)]
pub struct Services {
    /// Checkpoints, diffs, revert, files, worktrees.
    pub workspace: Arc<dyn WorkspaceService>,
    /// Cost estimates for agents that report none.
    pub cost: Arc<dyn CostEstimator>,
    /// The `telemetry/*` methods.
    pub telemetry: Arc<dyn TelemetryService>,
    /// What telemetry counts.
    pub observer: Arc<dyn Observer>,
    /// Wall-clock time.
    pub clock: Arc<dyn Clock>,
}

impl Default for Services {
    fn default() -> Self {
        Self {
            workspace: Arc::new(NoWorkspace),
            cost: Arc::new(NoCostEstimates),
            telemetry: Arc::new(TelemetryOff),
            observer: Arc::new(NoopObserver),
            clock: Arc::new(SystemClock),
        }
    }
}

impl std::fmt::Debug for Services {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Services").finish_non_exhaustive()
    }
}
