//! Naming a new session: one `session_title` event, at most once, never for
//! a resumed session nor for one opened with a title (`OpenParams.title`).
//!
//! Two sources, and the first title sent wins (the emitter refuses a
//! second):
//!
//! 1. **Codex's own name.** `thread/name/updated` for the session's own
//!    thread with a name that is not empty is passed on, without usage.
//! 2. **A title request** (unless `titles = false`), started beside the
//!    first turn, after its `turn_started`: a separate thread on the same
//!    app-server, started with `ephemeral: true` (not saved in the person's
//!    Codex history), a read-only sandbox, approval policy `never` and
//!    [`TITLE_INSTRUCTIONS`]; then one turn whose input is the text the
//!    person typed in the first prompt (cut to [`PROMPT_LIMIT`] characters)
//!    and whose `outputSchema` asks for `{"title": string}`. The title is
//!    sent with the usage of that thread. See [`request`] for the calls and
//!    [`choose`] for the model.
//!
//! Everything belonging to the title thread stays out of the session: the
//! pump hands every notification whose `threadId` is the title thread's to
//! the request (see [`route`]), and declines every server request for it.
//! A request that fails, times out or is refused ends quietly with a log
//! line, never an event or an error, and never touches the turn. Closing
//! the session aborts it (the task's handle lives in [`TitleLink`], which
//! `Shared::kill` empties).

mod choose;
mod request;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ac_driver_api::EmitError;
use ac_protocol::model::ContentBlock;
use serde_json::Value;
use tokio::sync::mpsc;

pub use choose::{TitleChoice, choose, lowest_effort};

use crate::config::Settings;
use crate::requests;
use crate::rpc::{AbortOnDrop, Inbound};
use crate::session::{Shared, State};
use crate::wire::server::ServerRequest;
use crate::wire::{METHOD_NOT_FOUND, RpcErrorObject};

/// The instructions of the title thread. Every agent that asks a model for
/// a title asks this.
pub const TITLE_INSTRUCTIONS: &str = "Write a short title, at most six words, for a coding session that starts with the message below. Answer with the title only: no quotes, no final full stop.";

/// The most characters of the first prompt sent with a title request.
pub const PROMPT_LIMIT: usize = 2000;

/// What a title request may cost on a model, by the model's id as Codex
/// lists it (its slug): the price of a typical title request at list
/// prices, `None` when unknown. Used only to compare models; the server
/// builds it from its model catalog.
#[derive(Clone)]
pub struct TitlePrices(Arc<PriceFn>);

/// A price lookup by model id.
type PriceFn = dyn Fn(&str) -> Option<f64> + Send + Sync;

impl TitlePrices {
    /// Prices from a lookup.
    pub fn new(lookup: impl Fn(&str) -> Option<f64> + Send + Sync + 'static) -> Self {
        Self(Arc::new(lookup))
    }

    /// The price for `model`; `None` when unknown or not a usable number.
    pub fn price(&self, model: &str) -> Option<f64> {
        (self.0)(model).filter(|p| p.is_finite() && *p >= 0.0)
    }
}

impl std::fmt::Debug for TitlePrices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TitlePrices").finish_non_exhaustive()
    }
}

/// What one session does about its title; part of the session's state.
#[derive(Debug, Clone, Default)]
pub struct Titling {
    /// The session may be named: new, and opened without a title.
    pub eligible: bool,
    /// Ask for a title beside the first turn.
    pub ask: bool,
    /// The first turn started (and with it the request, if any).
    pub first_turn_started: bool,
    /// The session was named.
    pub named: bool,
    /// `title_model`.
    pub title_model: Option<String>,
    /// How long a request may take.
    pub timeout: Duration,
    /// The session's working directory, for the title thread.
    pub cwd: String,
    /// Prices for choosing the cheapest model.
    pub prices: Option<TitlePrices>,
    /// Counts the driver's running title requests.
    pub running: Running,
}

/// How many title requests of one driver are running (their tasks exist).
#[derive(Debug, Clone, Default)]
pub struct Running(Arc<AtomicUsize>);

impl Running {
    /// The count now.
    pub fn get(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    /// Counts one more until the returned guard is dropped (with the task
    /// that owns it, also when it is aborted).
    fn enter(&self) -> RunningGuard {
        self.0.fetch_add(1, Ordering::SeqCst);
        RunningGuard(self.0.clone())
    }
}

/// See [`Running::enter`].
#[derive(Debug)]
pub(crate) struct RunningGuard(Arc<AtomicUsize>);

impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Titling {
    /// The plan for a session. `eligible`: a new session opened without a
    /// title.
    pub fn new(
        eligible: bool,
        settings: &Settings,
        cwd: String,
        prices: Option<TitlePrices>,
        running: Running,
    ) -> Self {
        Self {
            eligible,
            ask: eligible && settings.titles,
            first_turn_started: false,
            named: false,
            title_model: settings.title_model.clone(),
            timeout: settings.title_timeout,
            cwd,
            prices,
            running,
        }
    }

    /// A turn started with `input`: the text to ask a title for, once, on
    /// the first turn only. `None` when no request is due.
    pub fn first_turn(&mut self, input: &[ContentBlock]) -> Option<String> {
        let first = !self.first_turn_started;
        self.first_turn_started = true;
        if !first || !self.ask || self.named {
            return None;
        }
        prompt_text(input)
    }
}

/// The title request as the pump and `kill` see it.
#[derive(Debug, Default)]
pub struct TitleLink {
    /// The title thread, once started. Kept after the request ends, so
    /// anything late for it is still kept out of the session.
    pub thread: Option<String>,
    /// Where the title thread's notifications go while the request runs.
    pub tx: Option<mpsc::UnboundedSender<(String, Value)>>,
    /// The request's task; dropping it aborts the task.
    pub task: Option<AbortOnDrop>,
}

/// The text the person typed (text blocks only, not files, selections or
/// diagnostics), trimmed and cut to [`PROMPT_LIMIT`] characters. `None`
/// when there is none.
pub fn prompt_text(input: &[ContentBlock]) -> Option<String> {
    let parts: Vec<&str> = input
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text(t) => Some(t.text.trim()),
            _ => None,
        })
        .filter(|t| !t.is_empty())
        .collect();
    let text = parts.join("\n\n");
    if text.is_empty() {
        return None;
    }
    Some(match text.char_indices().nth(PROMPT_LIMIT) {
        Some((end, _)) => text[..end].trim_end().to_owned(),
        None => text,
    })
}

/// Starts the title request for `prompt`. Called by `start_turn` after
/// `turn_started` was sent, holding the state lock.
pub(crate) fn start(shared: &Arc<Shared>, st: &State, prompt: String) {
    let t = &st.titling;
    let choice = choose(
        &st.models,
        t.title_model.as_deref(),
        st.config.model.as_deref(),
        t.prices.as_ref(),
    );
    tracing::debug!(
        model = ?choice.model,
        effort = ?choice.effort,
        "codex driver: asking for a session title"
    );
    let job = request::Job {
        prompt,
        choice,
        cwd: t.cwd.clone(),
        timeout: t.timeout,
        billing: st.billing.clone(),
    };
    let guard = t.running.enter();
    let shared2 = shared.clone();
    let task = tokio::spawn(async move {
        let _guard = guard;
        request::run(shared2, job).await;
    });
    shared.title_link().task = Some(AbortOnDrop(task));
}

/// Takes a message for the title thread out of the session's stream:
/// hands a notification to the running request, declines a server
/// request. Returns every other message unchanged.
pub(crate) fn route(shared: &Shared, msg: Inbound) -> Option<Inbound> {
    let thread = match &msg {
        Inbound::Notification { params, .. } | Inbound::Request { params, .. } => {
            params.get("threadId").and_then(Value::as_str)
        }
        Inbound::Closed(_) => None,
    };
    let Some(thread) = thread else {
        return Some(msg);
    };
    let tx = {
        let link = shared.title_link();
        if link.thread.as_deref() != Some(thread) {
            return Some(msg);
        }
        link.tx.clone()
    };
    match msg {
        Inbound::Notification { method, params } => {
            if let Some(tx) = tx {
                let _ = tx.send((method, params));
            }
        }
        Inbound::Request { id, method, params } => {
            tracing::debug!(%method, "codex driver: declined a request of the title thread");
            let req = ServerRequest::parse(&method, params);
            match requests::open(&req, None) {
                Some((_, answerer)) => shared.rpc.respond(&id, Ok(&requests::decline(&answerer))),
                None => {
                    let err = RpcErrorObject {
                        code: METHOD_NOT_FOUND,
                        message: format!("`{method}` is not supported by this client"),
                        data: None,
                    };
                    shared.rpc.respond(&id, Err(&err));
                }
            }
        }
        Inbound::Closed(_) => {}
    }
    None
}

/// `thread/name/updated`: Codex named a thread. Passed on for the
/// session's own thread when the session may be named and was not yet.
pub(crate) async fn codex_named(
    shared: &Shared,
    st: &mut State,
    thread_id: &str,
    name: Option<String>,
) -> Result<(), EmitError> {
    if thread_id != shared.thread_id || !st.titling.eligible || st.titling.named {
        return Ok(());
    }
    let Some(name) = name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()) else {
        return Ok(());
    };
    match shared.emitter.session_title(name, None).await {
        Ok(()) => {
            st.titling.named = true;
            Ok(())
        }
        Err(EmitError::Invalid(m)) => {
            tracing::debug!("codex driver: Codex's thread name not passed on: {m}");
            st.titling.named = true;
            Ok(())
        }
        Err(e) => Err(e),
    }
}
