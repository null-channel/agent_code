//! The state one session shares between its methods and its pump task.
//!
//! Every event is sent while holding [`Shared::state`]'s lock, and methods
//! hold it across their app-server calls. So the pump cannot handle a
//! notification about a turn before `start_turn` has sent `turn_started`,
//! and nothing is sent once `close` has marked the session closed.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex as StdMutex;

use ac_driver_api::{EmitError, EventEmitter};
use ac_protocol::driver::DriverError;
use ac_protocol::model::{
    Billing, Capabilities, CostDetail, QuestionPrompt, Reasoning, Rewind, SessionConfig,
    SystemPrompt, UsageDetail,
};
use tokio::sync::Mutex;

use crate::config::{PERMISSION_MODES, config_options, find_model};
use crate::requests::Answerer;
use crate::rpc::{Rpc, RpcError};
use crate::title::{TitleLink, Titling};
use crate::usage::UsageTracker;
use crate::wire::RequestId;
use crate::wire::client::Model;

/// An open request and how to answer it.
#[derive(Debug, Clone)]
pub struct OpenRequest {
    /// The app-server's id for it.
    pub codex_id: RequestId,
    /// How to build the answer.
    pub answerer: Answerer,
}

/// Mutable session state.
#[derive(Debug)]
pub struct State {
    /// The running turn (Codex's turn id, also ours).
    pub turn: Option<String>,
    /// Turns this driver session started, in order.
    pub turns: Vec<String>,
    /// Turns removed by `rewind`.
    pub rewound: HashSet<String>,
    /// Codex item id to our item id, for items of the running turn.
    pub items: HashMap<String, String>,
    /// Child thread to subagent item in this turn (including finished children).
    pub(super) children: std::collections::BTreeMap<String, super::subagents::Child>,
    /// Every item id handed out.
    pub used_items: HashSet<String>,
    /// Our id of the running turn's plan item.
    pub plan_item: Option<String>,
    /// Open requests by our id.
    pub requests: HashMap<String, OpenRequest>,
    /// Message questions have no RPC id. Their answers steer this turn.
    pub async_questions: HashMap<String, QuestionPrompt>,
    /// Our request id by the app-server's.
    pub by_codex: HashMap<RequestId, String>,
    /// Every request id handed out.
    pub used_requests: HashSet<String>,
    /// Per-turn usage.
    pub usage: UsageTracker,
    /// The last non-retried error of the running turn.
    pub turn_error: Option<String>,
    /// `fatal` was sent (or the server dropped the channel).
    pub dead: bool,
    /// `close` ran.
    pub closed: bool,
    /// The configuration in effect.
    pub config: SessionConfig,
    /// The capabilities as last announced.
    pub caps: Capabilities,
    /// The model catalog.
    pub models: Vec<Model>,
    /// How the account pays.
    pub billing: Option<Billing>,
    /// Naming the session.
    pub titling: Titling,
}

impl State {
    /// A fresh state.
    pub fn new(config: SessionConfig, models: Vec<Model>, usage: UsageTracker) -> Self {
        let caps = capabilities(&models, config.model.as_deref());
        Self {
            turn: None,
            turns: Vec::new(),
            rewound: HashSet::new(),
            items: HashMap::new(),
            children: Default::default(),
            used_items: HashSet::new(),
            plan_item: None,
            requests: HashMap::new(),
            async_questions: HashMap::new(),
            by_codex: HashMap::new(),
            used_requests: HashSet::new(),
            usage,
            turn_error: None,
            dead: false,
            closed: false,
            config,
            caps,
            models,
            billing: None,
            titling: Titling::default(),
        }
    }

    /// A fresh item id for a Codex item id, unique in this session.
    pub fn item_id(&mut self, codex: &str) -> String {
        let mut id = codex.to_owned();
        let mut n = 2;
        while self.used_items.contains(&id) {
            id = format!("{codex}~{n}");
            n += 1;
        }
        self.used_items.insert(id.clone());
        self.items.insert(codex.to_owned(), id.clone());
        id
    }

    /// Fails a call on a session that is over.
    pub fn check_alive(&self) -> Result<(), DriverError> {
        if self.dead {
            return Err(DriverError::Crashed {
                message: "the Codex app-server is no longer running".into(),
            });
        }
        if self.closed {
            return Err(DriverError::InvalidState {
                message: "the session is closed".into(),
            });
        }
        Ok(())
    }

    /// Forgets what belongs to the turn that just ended.
    pub fn end_turn(&mut self) {
        self.turn = None;
        self.items.clear();
        self.children.clear();
        self.async_questions.clear();
        self.plan_item = None;
        self.turn_error = None;
    }
}

/// The capabilities for a model catalog and selected model.
pub fn capabilities(models: &[Model], model: Option<&str>) -> Capabilities {
    let current = model
        .and_then(|m| find_model(models, m))
        .or_else(|| models.iter().find(|m| m.is_default));
    Capabilities {
        resume: true,
        steer: true,
        fork: true,
        rewind: Rewind::Conversation,
        images: current.is_none_or(Model::takes_images),
        reasoning: Reasoning::Summary,
        plan: true,
        questions: true,
        subagents: true,
        usage: UsageDetail::PerTurn,
        cost: CostDetail::None,
        rate_limits: true,
        mcp_passthrough: true,
        system_prompt: SystemPrompt::Append,
        permission_modes: PERMISSION_MODES.to_vec(),
        config: config_options(models, model),
        commands: Vec::new(),
    }
}

/// What a session's methods and pump share.
pub struct Shared {
    /// The connection.
    pub rpc: Rpc,
    /// Sends events.
    pub emitter: EventEmitter,
    /// The Codex thread.
    pub thread_id: String,
    /// The state; see the module documentation.
    pub state: Mutex<State>,
    /// Dropping this stops the app-server.
    pub guard: StdMutex<Option<Box<dyn Send + Sync>>>,
    /// The capabilities as last announced, readable without the state lock.
    pub caps: StdMutex<Capabilities>,
    /// The title request's thread and task.
    pub title: StdMutex<TitleLink>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared")
            .field("thread_id", &self.thread_id)
            .finish_non_exhaustive()
    }
}

impl Shared {
    /// The capabilities as last announced.
    pub fn caps(&self) -> Capabilities {
        self.caps
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Records newly announced capabilities.
    pub fn set_caps(&self, caps: Capabilities) {
        *self
            .caps
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = caps;
    }

    /// The title request's link.
    pub fn title_link(&self) -> std::sync::MutexGuard<'_, TitleLink> {
        self.title
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Stops the app-server now, and the title request with it.
    pub fn kill(&self) {
        let task = self.title_link().task.take();
        drop(task);
        let guard = self
            .guard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        drop(guard);
    }

    /// Ends the session with one `fatal` event and stops the app-server.
    pub async fn fatal(&self, st: &mut State, message: String) {
        if !st.dead && !st.closed {
            let _ = self.emitter.fatal(DriverError::Crashed { message }).await;
        }
        st.dead = true;
        self.kill();
    }

    /// Maps a failed call to a driver error. A dead or unresponsive
    /// app-server ends the session with `fatal`.
    pub async fn call_failed(&self, st: &mut State, method: &str, e: RpcError) -> DriverError {
        match e {
            RpcError::Closed(m) => {
                let message = format!("the Codex app-server exited ({m})");
                self.fatal(st, message.clone()).await;
                DriverError::Crashed { message }
            }
            RpcError::Timeout(_) => {
                let message = format!("the Codex app-server did not answer `{method}`");
                self.fatal(st, message.clone()).await;
                DriverError::Crashed { message }
            }
            RpcError::Server(o) => DriverError::Agent {
                message: format!("`{method}` failed: {}", o.message),
            },
            RpcError::Decode { message, .. } => DriverError::Other {
                code: "internal".into(),
                message: format!("unexpected answer to `{method}`: {message}"),
            },
        }
    }

    /// Handles an emit failure inside a method: a closed channel means the
    /// server abandoned the session.
    pub fn emit_failed(&self, st: &mut State, e: EmitError) -> DriverError {
        match e {
            EmitError::Closed => {
                st.dead = true;
                self.kill();
                DriverError::Crashed {
                    message: "the session's event channel is closed".into(),
                }
            }
            EmitError::Invalid(m) => DriverError::Other {
                code: "internal".into(),
                message: m,
            },
        }
    }
}
