//! The title request: its own thread on the session's app-server.
//!
//! Calls, in order:
//!
//! 1. `thread/start` with `cwd` (the session's), `model` (see
//!    [`super::choose`]), `approvalPolicy: "never"`, `sandbox: "read-only"`,
//!    `developerInstructions` ([`TITLE_INSTRUCTIONS`]) and
//!    `ephemeral: true`.
//! 2. `turn/start` on that thread with the prompt's text as the only input,
//!    `model`, `effort`, `approvalPolicy: "never"`,
//!    `sandboxPolicy: {"type": "readOnly"}` and an `outputSchema` that asks
//!    for `{"title": string}`.
//! 3. When the time limit passes first: `turn/interrupt`.
//! 4. Always at the end: `thread/unsubscribe`.
//!
//! The answer is the turn's last `agentMessage`, read as `{"title": ...}`.
//! Its usage is the title thread's `thread/tokenUsage/updated` totals,
//! turned into usage the way a turn's are ([`UsageTracker`]).

use std::sync::Arc;
use std::time::Duration;

use ac_protocol::model::{Billing, ModelUsage, Usage};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{TITLE_INSTRUCTIONS, TitleChoice};
use crate::session::Shared;
use crate::usage::UsageTracker;
use crate::wire::client::{
    ThreadOpenResponse, ThreadStartParams, TurnInterruptParams, TurnStartParams, TurnStartResponse,
    UserInput,
};
use crate::wire::items::ThreadItem;
use crate::wire::notify::Notification;

/// How long the clean-up calls (`turn/interrupt`, `thread/unsubscribe`)
/// may take.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

/// One title request.
#[derive(Debug, Clone)]
pub(super) struct Job {
    /// The text to name.
    pub prompt: String,
    /// Model and effort.
    pub choice: TitleChoice,
    /// The session's working directory.
    pub cwd: String,
    /// The time limit.
    pub timeout: Duration,
    /// How the account pays, reported with the usage.
    pub billing: Option<Billing>,
}

/// What the request made.
#[derive(Debug)]
struct Made {
    title: String,
    usage: Option<Usage>,
}

/// How far the request got, for the clean-up.
#[derive(Debug, Default)]
struct Progress {
    thread: Option<String>,
    /// The title turn, while it runs.
    turn: Option<String>,
}

/// The `outputSchema` of the title turn.
pub(super) fn output_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"title": {"type": "string"}},
        "required": ["title"],
        "additionalProperties": false
    })
}

/// The title in an answer: a JSON object with a `title` string that is
/// not empty after trimming.
pub(super) fn parse_title(answer: &str) -> Option<String> {
    let v: Value = serde_json::from_str(answer.trim()).ok()?;
    let title = v.get("title")?.as_str()?.trim();
    (!title.is_empty()).then(|| title.to_owned())
}

/// Runs the request and sends the title. Never fails: every failure is a
/// log line.
pub(super) async fn run(shared: Arc<Shared>, job: Job) {
    let mut progress = Progress::default();
    let outcome = tokio::time::timeout(job.timeout, ask(&shared, &job, &mut progress)).await;
    match outcome {
        Ok(Ok(made)) => send(&shared, made).await,
        Ok(Err(why)) => tracing::info!("codex driver: no session title: {why}"),
        Err(_) => {
            tracing::info!(
                "codex driver: no session title: the request took longer than {:?}",
                job.timeout
            );
            if let (Some(thread), Some(turn)) = (&progress.thread, &progress.turn) {
                let p = TurnInterruptParams {
                    thread_id: thread.clone(),
                    turn_id: turn.clone(),
                };
                let call = shared.rpc.call_value("turn/interrupt", &p);
                if let Ok(Err(e)) = tokio::time::timeout(CLEANUP_TIMEOUT, call).await {
                    tracing::debug!("codex driver: interrupting the title turn failed: {e}");
                }
            }
        }
    }
    shared.title_link().tx = None;
    if let Some(thread) = progress.thread {
        let p = json!({"threadId": thread});
        let call = shared.rpc.call_value("thread/unsubscribe", &p);
        let _ = tokio::time::timeout(CLEANUP_TIMEOUT, call).await;
    }
}

async fn ask(shared: &Shared, job: &Job, progress: &mut Progress) -> Result<Made, String> {
    let start = ThreadStartParams {
        cwd: job.cwd.clone(),
        model: job.choice.model.clone(),
        approval_policy: Some("never".into()),
        sandbox: Some("read-only".into()),
        developer_instructions: Some(TITLE_INSTRUCTIONS.into()),
        config: None,
        ephemeral: Some(true),
    };
    let opened: ThreadOpenResponse = shared
        .rpc
        .call("thread/start", &start)
        .await
        .map_err(|e| format!("`thread/start` failed: {e}"))?;
    let thread = opened.thread.id;
    if thread.is_empty() || thread == shared.thread_id {
        return Err(format!(
            "`thread/start` returned an unusable thread id `{thread}`"
        ));
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    {
        // Registered before `turn/start` is sent, so everything the title
        // turn produces is routed here.
        let mut link = shared.title_link();
        link.thread = Some(thread.clone());
        link.tx = Some(tx);
    }
    progress.thread = Some(thread.clone());

    let turn = TurnStartParams {
        thread_id: thread.clone(),
        input: vec![UserInput::Text {
            text: job.prompt.clone(),
        }],
        model: job.choice.model.clone(),
        effort: job.choice.effort.clone(),
        approval_policy: Some("never".into()),
        sandbox_policy: Some(json!({"type": "readOnly"})),
        output_schema: Some(output_schema()),
    };
    let started: TurnStartResponse = shared
        .rpc
        .call("turn/start", &turn)
        .await
        .map_err(|e| format!("`turn/start` failed: {e}"))?;
    let turn_id = started.turn.id;
    progress.turn = Some(turn_id.clone());
    let model = opened.model.or_else(|| job.choice.model.clone());

    let mut tracker = UsageTracker::fresh();
    tracker.set_billing(job.billing.clone());
    tracker.turn_started();
    let mut usage = None;
    let mut answer = None;
    let mut error = None;
    while let Some((method, params)) = rx.recv().await {
        match Notification::parse(&method, params) {
            Notification::ItemCompleted(e) => {
                if let ThreadItem::AgentMessage { text, .. } = e.item {
                    answer = Some(text);
                }
            }
            Notification::TokenUsage(u) => usage = tracker.update(&u.token_usage, true),
            Notification::Error {
                error: e,
                will_retry: false,
                ..
            } => error = Some(e.message),
            Notification::TurnCompleted { turn, .. }
                if turn_id.is_empty() || turn.id == turn_id =>
            {
                progress.turn = None;
                if turn.status != "completed" {
                    let why = turn
                        .error
                        .map(|e| e.message)
                        .filter(|m| !m.is_empty())
                        .or(error)
                        .unwrap_or_default();
                    return Err(format!("the title turn ended `{}`: {why}", turn.status));
                }
                let answer = answer.ok_or("the title turn gave no answer")?;
                let title = parse_title(&answer)
                    .ok_or_else(|| format!("the answer is not a title: {answer:?}"))?;
                tracing::debug!(?model, "codex driver: made a session title");
                return Ok(Made {
                    title,
                    usage: usage.map(|u| title_usage(u, model.clone())),
                });
            }
            _ => {}
        }
    }
    Err("the app-server stopped sending".into())
}

/// The title thread's usage as the title's: its tokens and billing, and the
/// model that made it in the one `models` entry a title may carry, so the
/// server records and prices the row under that model and not the
/// session's. Its context is the title thread's, not the session's, so it
/// is left out.
fn title_usage(mut u: Usage, model: Option<String>) -> Usage {
    u.context = None;
    u.models.clear();
    if let Some(model) = model.filter(|m| !m.trim().is_empty())
        && u.tokens.is_some()
    {
        u.models.push(ModelUsage {
            model,
            tokens: u.tokens.clone(),
            cost: None,
        });
    }
    u
}

/// Sends the title unless the session was named meanwhile or is over.
async fn send(shared: &Shared, made: Made) {
    let mut st = shared.state.lock().await;
    if st.closed || st.dead {
        return;
    }
    if st.titling.named {
        tracing::debug!("codex driver: the session was named first; title dropped");
        return;
    }
    match shared.emitter.session_title(made.title, made.usage).await {
        Ok(()) => st.titling.named = true,
        Err(e) => tracing::debug!("codex driver: the session title was not sent: {e}"),
    }
}
