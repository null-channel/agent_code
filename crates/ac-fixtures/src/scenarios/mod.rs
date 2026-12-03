//! The scenarios: what each transcript shows and how it is driven.
//!
//! Every scenario runs on a fresh server (see [`crate::recorder`]). Most
//! are one turn of one built-in mock script; the rest drive several
//! clients, reconnects, paging and errors by hand.

/// A [`Runner::Custom`] from an `async fn(&mut Recorder) -> Result<(), FixtureError>`.
macro_rules! custom {
    ($f:path) => {{
        fn run(
            r: &mut $crate::recorder::Recorder,
        ) -> futures::future::LocalBoxFuture<'_, Result<(), $crate::recorder::FixtureError>>
        {
            Box::pin($f(r))
        }
        $crate::scenarios::Runner::Custom(run)
    }};
}

mod session;
mod sync;
mod turns;

use ac_protocol::events::{Event, EventPayload};
use futures::future::LocalBoxFuture;
use serde_json::{Value, json};

use crate::Transcript;
use crate::recorder::{FixtureError, HeaderInfo, RecClient, Recorder, ServerSetup};

/// A scenario's body: drives the recorder's server through its clients.
pub type RunFn = for<'a> fn(&'a mut Recorder) -> LocalBoxFuture<'a, Result<(), FixtureError>>;

/// How a scenario runs.
#[derive(Clone, Copy)]
pub enum Runner {
    /// One client creates a session, subscribes, and runs one turn of the
    /// scenario's script with this prompt.
    SingleTurn {
        /// The prompt after the `script:` line.
        prompt: &'static str,
    },
    /// A scenario written by hand.
    Custom(RunFn),
}

/// One scenario.
#[derive(Clone, Copy)]
pub struct Scenario {
    /// The name, also the file name.
    pub name: &'static str,
    /// One line about what it shows.
    pub description: &'static str,
    /// The main mock script.
    pub script: &'static str,
    /// Every mock script its turns use.
    pub scripts: &'static [&'static str],
    /// How the server is built.
    pub setup: fn() -> ServerSetup,
    /// How it runs.
    pub runner: Runner,
}

impl std::fmt::Debug for Scenario {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scenario")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

fn default_setup() -> ServerSetup {
    ServerSetup::default()
}

const fn single(
    name: &'static str,
    description: &'static str,
    script: &'static str,
    scripts: &'static [&'static str],
    prompt: &'static str,
) -> Scenario {
    Scenario {
        name,
        description,
        script,
        scripts,
        setup: default_setup,
        runner: Runner::SingleTurn { prompt },
    }
}

/// Every scenario, in a stable order.
pub fn all() -> Vec<Scenario> {
    let mut v = vec![
        single(
            "plain_reply",
            "A plain turn: the user's message and a short reply, with usage.",
            "plain",
            &["plain"],
            "Hello there",
        ),
        single(
            "long_reply",
            "A long reply streamed in many small deltas.",
            "long",
            &["long"],
            "Tell me a story",
        ),
        single(
            "reasoning_reply",
            "Reasoning streamed first, then the reply.",
            "reasoning",
            &["reasoning"],
            "Think first",
        ),
        single(
            "tool_diff",
            "An edit tool call that gains a diff, then a reply.",
            "diff",
            &["diff"],
            "Fix the typo",
        ),
        single(
            "command_output",
            "A command whose terminal output streams, then its exit code.",
            "command",
            &["command"],
            "Run the tests",
        ),
        single(
            "plan",
            "A plan whose entries progress and complete.",
            "plan",
            &["plan"],
            "Make a plan",
        ),
        single(
            "subagent",
            "A subagent tool call with nested items (parent_id).",
            "subagent",
            &["subagent"],
            "Delegate the search",
        ),
        single(
            "usage",
            "Running usage, then final usage with per-model figures and cost.",
            "usage",
            &["usage"],
            "Count tokens",
        ),
        single(
            "rate_limit",
            "A rate-limit warning (rate_limit.updated) during a turn.",
            "rate_limit",
            &["rate_limit"],
            "Keep going",
        ),
        single(
            "failed_turn",
            "A turn that fails: stop reason error, status failed.",
            "fail",
            &["fail"],
            "Try something",
        ),
    ];
    v.extend(turns::scenarios());
    v.extend(sync::scenarios());
    v.extend(session::scenarios());
    v
}

/// The scenario with this name.
pub fn find(name: &str) -> Option<Scenario> {
    all().into_iter().find(|s| s.name == name)
}

/// Records one scenario on a fresh runtime with a paused clock.
///
/// The runtime runs tasks woken on its own thread before tasks woken from
/// other threads (the store's), so when a request's answer and the
/// session's next event are both ready, the order does not depend on how
/// fast the store's threads happen to be.
pub fn record(s: &Scenario) -> Result<Transcript, FixtureError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .global_queue_interval(u32::MAX)
        .build()?;
    let setup = (s.setup)();
    let header = HeaderInfo {
        scenario: s.name.to_owned(),
        description: s.description.to_owned(),
        script: s.script.to_owned(),
        scripts: s.scripts.iter().map(|x| (*x).to_owned()).collect(),
    };
    let runner = s.runner;
    let script = s.script;
    rt.block_on(async move {
        let mut rec = Recorder::start(&setup).await?;
        match runner {
            Runner::SingleTurn { prompt } => single_turn(&mut rec, script, prompt).await?,
            Runner::Custom(f) => f(&mut rec).await?,
        }
        Ok(rec.finish(header).await)
    })
}

async fn single_turn(rec: &mut Recorder, script: &str, prompt: &str) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Fixture").await?;
    a.subscribe(&sid, None, None).await?;
    run_turn(&mut a, &sid, &prompt_for(script, prompt)).await?;
    Ok(())
}

// Helpers shared by the scenarios.

/// The prompt that selects a mock script.
pub(crate) fn prompt_for(script: &str, prompt: &str) -> String {
    format!("script: {script}\n{prompt}")
}

/// Client `a`: a Neovim-like editor.
pub(crate) async fn editor(rec: &Recorder) -> Result<RecClient, FixtureError> {
    rec.client("a", "agentcode.nvim", "editor").await
}

/// Client `b`: a web client.
pub(crate) async fn web(rec: &Recorder) -> Result<RecClient, FixtureError> {
    rec.client("b", "agentcode.web", "web").await
}

fn str_at<'v>(v: &'v Value, path: &[&str], what: &str) -> Result<&'v str, FixtureError> {
    let mut cur = v;
    for p in path {
        cur = cur.get(*p).unwrap_or(&Value::Null);
    }
    cur.as_str()
        .ok_or_else(|| FixtureError::Unexpected(format!("no {what} in {v}")))
}

/// `session/create` on the mock agent; returns the session id.
pub(crate) async fn create(
    rec: &Recorder,
    c: &mut RecClient,
    title: &str,
) -> Result<String, FixtureError> {
    let r = c
        .call(
            "session/create",
            json!({"project_id": rec.project_id(), "agent_id": "mock", "title": title}),
        )
        .await?;
    Ok(str_at(&r, &["session", "id"], "session id")?.to_owned())
}

/// The text input of a turn.
pub(crate) fn text_input(prompt: &str) -> Value {
    json!([{"type": "text", "text": prompt}])
}

/// `turn/start` with a text prompt; returns the turn id.
pub(crate) async fn start(
    c: &mut RecClient,
    sid: &str,
    prompt: &str,
) -> Result<String, FixtureError> {
    let r = c
        .call(
            "turn/start",
            json!({"session_id": sid, "input": text_input(prompt)}),
        )
        .await?;
    Ok(str_at(&r, &["turn_id"], "turn id")?.to_owned())
}

/// Starts a turn and waits for its end, then lets the server settle.
pub(crate) async fn run_turn(
    c: &mut RecClient,
    sid: &str,
    prompt: &str,
) -> Result<String, FixtureError> {
    let tid = start(c, sid, prompt).await?;
    c.until("turn.completed").await?;
    c.settle().await?;
    Ok(tid)
}

/// The id of the first request opened in these events.
pub(crate) fn opened_request(events: &[Event]) -> Result<String, FixtureError> {
    events
        .iter()
        .find_map(|e| match &e.payload {
            EventPayload::RequestOpened(d) => Some(d.request.id.to_string()),
            _ => None,
        })
        .ok_or_else(|| FixtureError::Unexpected("no request was opened".into()))
}

/// `request/respond`.
pub(crate) async fn respond(
    c: &mut RecClient,
    sid: &str,
    request_id: &str,
    resolution: Value,
) -> Result<Value, FixtureError> {
    c.call(
        "request/respond",
        json!({"session_id": sid, "request_id": request_id, "resolution": resolution}),
    )
    .await
}

/// A permission answer choosing this option.
pub(crate) fn option(id: &str) -> Value {
    json!({"type": "option", "option_id": id})
}
