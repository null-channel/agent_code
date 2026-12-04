//! The state one session shares between the [`crate::AcpSession`] methods,
//! the pump that reads the agent, and the helper tasks (terminal watchers,
//! the cancel grace timer, host calls).
//!
//! Locking: [`Inner::st`] is a plain mutex and is never held across an
//! `.await`. `lifecycle` orders `ready`, `fatal` and `close`: the pump holds
//! it while it handles one message, so neither can interleave with it.
//! `tool_emit` serialises "render a tool call, then emit it" so two tasks
//! never send stale bodies out of order.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_driver_api::{DriverHost, EventEmitter};
use ac_protocol::driver::DriverError;
use ac_protocol::jsonrpc::RpcId;
use ac_protocol::model::{Capabilities, SessionConfig};
use agent_client_protocol::v1::schema as acp;
use serde_json::Value;
use tokio::task::JoinHandle;

use crate::config::ConfigModel;
use crate::connect::AgentHandle;
use crate::convert::TermInfo;
use crate::elicit::Form;
use crate::rpc::{Connection, IoTasks};
use crate::settings::AcpSettings;
use crate::usage::UsageTracker;

/// Where the session is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// `open` is running; nothing may be emitted.
    Opening,
    /// `ready` was sent.
    Ready,
    /// The agent died (and `fatal` was sent if `ready` had been).
    Dead,
    /// `close` was called; no `fatal` is sent any more.
    Closed,
}

#[derive(Debug, Clone)]
pub(crate) struct TurnState {
    pub id: String,
    pub cancel_requested: bool,
}

/// The agent message or reasoning item being streamed.
#[derive(Debug, Clone)]
pub(crate) struct TextItem {
    pub item_id: String,
    pub message_id: Option<String>,
}

/// What the agent has told us about one tool call.
#[derive(Debug, Clone)]
pub(crate) struct ToolState {
    pub item_id: String,
    pub open: bool,
    pub title: String,
    pub name: Option<String>,
    pub kind: acp::ToolKind,
    pub status: acp::ToolCallStatus,
    pub content: Vec<acp::ToolCallContent>,
    pub locations: Vec<acp::ToolCallLocation>,
    pub raw_input: Option<Value>,
    pub raw_output: Option<Value>,
    /// Terminals a watcher streams into this item.
    pub watched: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum PendingKind {
    Permission {
        option_ids: Vec<String>,
        /// The option chosen for a `declined` resolution.
        reject: Option<String>,
    },
    Question(Form),
}

/// A request the agent waits on, by our request id.
#[derive(Debug, Clone)]
pub(crate) struct PendingRequest {
    pub rpc_id: RpcId,
    pub kind: PendingKind,
}

#[derive(Debug)]
pub(crate) struct State {
    pub session_id: Option<String>,
    pub caps: Capabilities,
    pub config: ConfigModel,
    /// The agent offers `session/close`.
    pub can_close: bool,
    pub turn: Option<TurnState>,
    pub message: Option<TextItem>,
    pub thought: Option<TextItem>,
    pub tools: HashMap<String, ToolState>,
    pub plan_item: Option<String>,
    pub requests: HashMap<String, PendingRequest>,
    pub terminals: HashMap<String, TermInfo>,
    pub usage: UsageTracker,
    /// The agent's title may still be passed on: the session is new, was not
    /// opened with a title, and has not been named yet.
    pub may_name: bool,
}

impl State {
    /// The configuration in effect.
    pub fn session_config(&self) -> SessionConfig {
        self.config.session_config()
    }

    /// Recomputes the config-derived capabilities; returns true when they
    /// changed.
    pub fn refresh_config_caps(&mut self) -> bool {
        let config = self.config.config_options();
        let modes = self.config.permission_modes();
        let changed = config != self.caps.config || modes != self.caps.permission_modes;
        self.caps.config = config;
        self.caps.permission_modes = modes;
        changed
    }
}

pub(crate) struct Inner {
    pub conn: Connection,
    pub emitter: EventEmitter,
    pub host: Arc<dyn DriverHost>,
    pub settings: AcpSettings,
    pub cwd: String,
    state: Mutex<State>,
    pub lifecycle: tokio::sync::Mutex<Phase>,
    pub tool_emit: tokio::sync::Mutex<()>,
    agent: Box<dyn AgentHandle>,
    io: IoTasks,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Inner {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        conn: Connection,
        emitter: EventEmitter,
        host: Arc<dyn DriverHost>,
        settings: AcpSettings,
        cwd: String,
        agent: Box<dyn AgentHandle>,
        io: IoTasks,
        fresh: bool,
    ) -> Self {
        let config = ConfigModel::new(settings.permission_modes.as_deref());
        Self {
            conn,
            emitter,
            host,
            settings,
            cwd,
            state: Mutex::new(State {
                session_id: None,
                caps: Capabilities::default(),
                config,
                can_close: false,
                turn: None,
                message: None,
                thought: None,
                tools: HashMap::new(),
                plan_item: None,
                requests: HashMap::new(),
                terminals: HashMap::new(),
                usage: UsageTracker::new(fresh),
                may_name: fresh,
            }),
            lifecycle: tokio::sync::Mutex::new(Phase::Opening),
            tool_emit: tokio::sync::Mutex::new(()),
            agent,
            io,
            tasks: Mutex::new(Vec::new()),
        }
    }

    /// The session state. Never hold the guard across an `.await`.
    pub fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps a task so shutdown can stop it.
    pub fn add_task(&self, task: JoinHandle<()>) {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        tasks.retain(|t| !t.is_finished());
        tasks.push(task);
    }

    /// Stops everything at once: helper tasks, the I/O tasks and the agent.
    /// Idempotent; safe from `Drop`.
    pub fn shutdown(&self) {
        self.conn.close();
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap_or_else(PoisonError::into_inner));
        for t in tasks {
            t.abort();
        }
        for t in &self.io.tasks {
            t.abort();
        }
        self.agent.kill();
    }

    /// A message for an agent that stopped: why, its exit status and the
    /// tail of its stderr (bounded, and labelled as the agent's).
    pub async fn crash_message(&self, why: &str) -> String {
        let mut status = None;
        for _ in 0..20 {
            status = self.agent.exit_status();
            if status.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let mut msg = why.to_owned();
        if let Some(s) = status {
            msg.push_str(&format!(" ({s})"));
        }
        msg.push_str(&crate::shown::stderr_suffix(&self.io.stderr_tail()));
        msg
    }

    /// The error for a call that failed because the agent is gone.
    pub async fn crashed(&self, why: &str) -> DriverError {
        DriverError::Crashed {
            message: self.crash_message(why).await,
        }
    }

    /// The ACP session id (empty before the session exists).
    pub fn session_id(&self) -> String {
        self.st().session_id.clone().unwrap_or_default()
    }
}
