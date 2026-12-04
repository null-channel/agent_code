//! Finalising a turn's usage: the driver's report plus what the server
//! measured, with cost completed from the catalog (metrics.md 1.2 and 1.3).

use ac_protocol::methods::usage::{UsagePurpose, UsageRow};
use ac_protocol::model::{Billing, Changes, ContextUsage, Durations, TokenUsage, Usage};
use ac_protocol::{AgentId, DriverKind, ProjectId, SessionId, Timestamp, TurnId};

use crate::estimate::CostEstimator;

/// Who a usage row belongs to and when it started.
#[derive(Debug, Clone, PartialEq)]
pub struct RowContext {
    /// The turn. `None` for a background call outside any turn.
    pub turn_id: Option<TurnId>,
    /// The session.
    pub session_id: SessionId,
    /// The project.
    pub project_id: ProjectId,
    /// The agent.
    pub agent_id: AgentId,
    /// The driver kind.
    pub driver: DriverKind,
    /// Why the model was called.
    pub purpose: UsagePurpose,
    /// When the turn or call started.
    pub started_at: Timestamp,
}

/// Wall-clock time the server measured for a turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timing {
    /// From start to end, in milliseconds.
    pub total_ms: u64,
    /// Time spent waiting for a person to answer requests, in milliseconds.
    pub waiting_ms: u64,
}

impl Timing {
    /// Timing from the turn's start and end times and the waiting time.
    /// An end before the start counts as zero.
    pub fn between(started_at: Timestamp, ended_at: Timestamp, waiting_ms: u64) -> Self {
        let total = ended_at
            .unix_millis()
            .saturating_sub(started_at.unix_millis());
        Self {
            total_ms: u64::try_from(total).unwrap_or(0),
            waiting_ms,
        }
    }

    /// The protocol's durations: `working` is `total` minus `waiting`, and
    /// `waiting` is capped at `total`.
    pub fn durations(self) -> Durations {
        let waiting = self.waiting_ms.min(self.total_ms);
        Durations {
            total: self.total_ms,
            working: self.total_ms - waiting,
            waiting,
        }
    }
}

/// What the server measured itself. Each member is `None` when it was not
/// measured.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Measured {
    /// Durations. Drivers never report these.
    pub timing: Option<Timing>,
    /// Tool calls counted from the turn's items. When `None`, the driver's
    /// count is used if it gave one.
    pub tool_calls: Option<u64>,
    /// Changes between the checkpoints before and after the turn. `None`
    /// when there are no checkpoints. Drivers never report these.
    pub changes: Option<Changes>,
}

/// Everything [`finalize_turn`] needs.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnUsageInput {
    /// Whose row this is.
    pub context: RowContext,
    /// The model the turn ran on: as the agent reported it, else as
    /// configured. `None` when not known.
    pub model: Option<String>,
    /// How the agent is billed (from the agent's configuration or its
    /// probe). `None` when not known; the driver's report is used then.
    pub billing: Option<Billing>,
    /// The per-turn usage the driver reported (`turn_completed.usage`, or
    /// the last `usage` event). `None` when it reported nothing.
    pub reported: Option<Usage>,
    /// What the server measured.
    pub measured: Measured,
}

/// Produces a turn's final [`UsageRow`]; its `usage` is also the turn's
/// `usage`.
///
/// - Tokens, context and per-model figures are the driver's, unchanged
///   except that an empty token set and a context with size zero become
///   absent.
/// - Cost keeps the reported figure when there is one; otherwise it is
///   estimated from the catalog and labelled `estimated`; otherwise it is
///   absent. See [`CostEstimator::complete`].
/// - Billing is `billing`, else the driver's, with a known value preferred
///   over `unknown`; never `mixed` for one turn.
/// - Durations and changes are the server's measurements only; tool calls
///   are the server's count, else the driver's.
/// - The row's model is `model`, else the only per-model entry's.
/// - A row that is not a turn (a background call: a title, compaction)
///   carries no context, durations, tool calls or changes, whatever the
///   driver reported: it is not the session's latest context and took no
///   time of the session's, so only its tokens and cost add to totals.
pub fn finalize_turn(estimator: &CostEstimator, input: TurnUsageInput) -> UsageRow {
    let TurnUsageInput {
        context,
        model,
        billing,
        reported,
        measured,
    } = input;
    let reported = reported.unwrap_or_default();
    let turn = context.purpose == UsagePurpose::Turn;
    let model =
        model
            .filter(|m| !m.trim().is_empty())
            .or_else(|| match reported.models.as_slice() {
                [only] => Some(only.model.clone()),
                _ => None,
            });
    let usage = Usage {
        tokens: reported.tokens.filter(|t| *t != TokenUsage::default()),
        cost: reported.cost,
        billing: pick_billing(billing, reported.billing),
        context: reported.context.filter(valid_context).filter(|_| turn),
        duration_ms: measured.timing.map(Timing::durations).filter(|_| turn),
        tool_calls: measured.tool_calls.or(reported.tool_calls).filter(|_| turn),
        changes: measured.changes.filter(|_| turn),
        models: reported.models,
    };
    let usage = estimator.complete(usage, model.as_deref());
    UsageRow {
        turn_id: context.turn_id,
        session_id: context.session_id,
        project_id: context.project_id,
        agent_id: context.agent_id,
        driver: context.driver,
        model,
        purpose: context.purpose,
        started_at: context.started_at,
        usage,
    }
}

/// Live usage during a turn: the driver's running figures for the turn with
/// cost completed and billing set. Durations and changes are left to the
/// final row.
pub fn live_usage(
    estimator: &CostEstimator,
    reported: Usage,
    model: Option<&str>,
    billing: Option<Billing>,
) -> Usage {
    let billing = pick_billing(billing, reported.billing.clone());
    let usage = Usage {
        tokens: reported.tokens.filter(|t| *t != TokenUsage::default()),
        context: reported.context.filter(valid_context),
        billing,
        duration_ms: None,
        changes: None,
        ..reported
    };
    estimator.complete(usage, model)
}

fn valid_context(c: &ContextUsage) -> bool {
    c.size > 0
}

/// A turn's billing: the configured value, else the driver's. A known
/// value (anything but `unknown`) wins over `unknown` from either side, so
/// a configuration that says "not known" does not hide what the driver
/// reported.
fn pick_billing(configured: Option<Billing>, reported: Option<Billing>) -> Option<Billing> {
    let (configured, reported) = (turn_billing(configured), turn_billing(reported));
    let known = |b: &Billing| *b != Billing::NotKnown;
    configured
        .clone()
        .filter(known)
        .or_else(|| reported.clone().filter(known))
        .or(configured)
        .or(reported)
}

/// `mixed` only describes totals; for one turn it means "not known".
fn turn_billing(b: Option<Billing>) -> Option<Billing> {
    b.filter(|b| *b != Billing::Mixed)
}
