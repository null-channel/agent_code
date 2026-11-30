//! The mock driver: a complete, deterministic [`Driver`] whose turns follow
//! scripts. Kind `mock`.
//!
//! The server, the fixture recorder and every client's end-to-end tests use
//! it to exercise the whole system without a real model.
//!
//! # Choosing a script
//!
//! Works end to end with nothing but prompt text and agent settings:
//!
//! 1. A prompt whose first line is `script: <name>` runs that script; the
//!    rest of the prompt is the script's `{prompt}`.
//! 2. A prompt starting with `script-json:` runs the JSON [`Script`] that
//!    follows.
//! 3. Otherwise the agent's `script` setting names the script.
//! 4. Otherwise `plain`, which replies `You said: <prompt>`.
//!
//! Names are looked up in the agent's `scripts` setting first, then in the
//! built-in library ([`library::names`]). An unknown name fails the turn
//! with a message listing the known names.
//!
//! # Agent settings
//!
//! Read from `OpenParams::agent_settings` (an agent's config entry), all
//! optional; unknown keys are ignored:
//!
//! ```toml
//! [agents.test]
//! driver = "mock"
//! script = "permission"                  # default script
//! capabilities = { steer = false, rewind = "none" }   # over the defaults
//! config_effects = { model = "restart_required" }
//! # scripts.<name> = { steps = [...] }    # extra named scripts
//! # open_error = { code = "not_authenticated", message = "sign in" }
//! # probe = { installed = false, message = "not installed" }
//! ```
//!
//! `capabilities` keys replace the matching members of
//! [`default_capabilities`], which declare everything. `config_effects`
//! sets what `set_config` answers per key (default `next_turn` for `model`
//! and `effort`, `immediate` otherwise).
//!
//! # Behaviour
//!
//! - Turn ids are `<session>.<epoch>.<n>` (see [`MockDriver`]); item and
//!   request ids of a turn are prefixed with the turn id.
//! - `steer` (with the capability) is acknowledged by an agent message
//!   `Steered: <text>` at the next step, or at once while the script waits.
//! - The conversation history is the list of prompts of its turns.
//!   `rewind` removes turns from it, `fork` copies it into a new session,
//!   and the resume token restores it; the `history` script shows it.
//! - Images without the `images` capability are refused as `unsupported`.
//! - Time comes from Tokio's clock, so tests run under a paused clock
//!   (`#[tokio::test(start_paused = true)]`) and never sleep for real.

pub mod library;
mod runner;
pub mod script;
mod session;

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ac_protocol::DriverKind;
use ac_protocol::driver::{
    DriverDescriptor, DriverError, DriverProbeParams, OpenParams, ProbeReport, ReadyEvent,
    ResumeToken,
};
use ac_protocol::model::{
    Capabilities, ConfigChoice, ConfigEffect, ConfigOption, ConfigOptionKind, ConfigValue,
    CostDetail, ModelInfo, PermissionMode, Reasoning, Rewind, SlashCommand, SystemPrompt,
    UsageDetail,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub use script::{SCRIPT_JSON_MARKER, SCRIPT_MARKER, Script, Selection, Step, select};
pub use session::MockSession;

use crate::driver::{Driver, DriverSession, EventSender, unsupported};
use crate::emit::EventEmitter;
use crate::host::DriverHost;
use session::{HistoryEntry, Shared};

/// The mock driver's kind, as written in config.
pub const MOCK_KIND: &str = "mock";

/// The mock's settings, parsed from `OpenParams::agent_settings`. See the
/// module documentation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MockSettings {
    /// The script for prompts that select none.
    pub script: Option<String>,
    /// Extra named scripts, looked up before the built-in ones.
    pub scripts: BTreeMap<String, Script>,
    /// Members replacing those of [`default_capabilities`].
    pub capabilities: Map<String, Value>,
    /// What `set_config` answers, by key.
    pub config_effects: BTreeMap<String, ConfigEffect>,
    /// Makes `open` fail with this error.
    pub open_error: Option<DriverError>,
    /// Makes `probe` return this report.
    pub probe: Option<ProbeReport>,
}

impl MockSettings {
    /// Parses agent settings; unknown keys are ignored.
    pub fn from_agent_settings(settings: &Map<String, Value>) -> Result<Self, DriverError> {
        serde_json::from_value(Value::Object(settings.clone())).map_err(|e| {
            DriverError::InvalidParams {
                message: format!("invalid mock agent settings: {e}"),
            }
        })
    }

    /// The session capabilities these settings give.
    pub fn capabilities(&self) -> Result<Capabilities, DriverError> {
        let mut base = match serde_json::to_value(default_capabilities()) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        };
        base.extend(self.capabilities.clone());
        serde_json::from_value(Value::Object(base)).map_err(|e| DriverError::InvalidParams {
            message: format!("invalid mock capabilities: {e}"),
        })
    }

    /// The agent settings that select these settings (the inverse of
    /// [`MockSettings::from_agent_settings`]).
    pub fn to_agent_settings(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        }
    }
}

fn choice(value: &str, label: &str) -> ConfigChoice {
    ConfigChoice {
        value: ConfigValue::from(value),
        label: label.to_owned(),
        description: None,
    }
}

/// The mock's default capabilities: everything declared, so each test turns
/// off what it wants to see missing.
pub fn default_capabilities() -> Capabilities {
    Capabilities {
        resume: true,
        steer: true,
        fork: true,
        rewind: Rewind::Conversation,
        images: true,
        reasoning: Reasoning::Full,
        plan: true,
        questions: true,
        subagents: true,
        usage: UsageDetail::PerModel,
        cost: CostDetail::PerTurn,
        rate_limits: true,
        mcp_passthrough: true,
        system_prompt: SystemPrompt::Append,
        permission_modes: vec![
            PermissionMode::Ask,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
            PermissionMode::Auto,
            PermissionMode::FullAccess,
        ],
        config: vec![
            ConfigOption {
                key: "model".into(),
                label: "Model".into(),
                description: None,
                kind: ConfigOptionKind::Select,
                choices: vec![
                    choice("mock-small", "Mock Small"),
                    choice("mock-large", "Mock Large"),
                ],
                default: Some("mock-small".into()),
            },
            ConfigOption {
                key: "effort".into(),
                label: "Effort".into(),
                description: None,
                kind: ConfigOptionKind::Select,
                choices: vec![choice("low", "Low"), choice("high", "High")],
                default: Some("low".into()),
            },
            ConfigOption {
                key: "verbose".into(),
                label: "Verbose".into(),
                description: Some("A driver-defined boolean option.".into()),
                kind: ConfigOptionKind::Boolean,
                choices: vec![],
                default: Some(false.into()),
            },
        ],
        commands: vec![SlashCommand {
            name: "compact".into(),
            description: Some("Pretend to compact the context.".into()),
        }],
    }
}

/// What a mock resume token holds (JSON inside the opaque token).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct TokenData {
    pub mock: u32,
    pub session: String,
    #[serde(default)]
    pub fork: bool,
    #[serde(default)]
    pub history: Vec<HistoryEntry>,
    /// The number of the open that issued the token (1 for a new session).
    #[serde(default)]
    pub epoch: u64,
}

impl TokenData {
    pub(crate) fn token(&self) -> ResumeToken {
        ResumeToken(serde_json::to_string(self).unwrap_or_default())
    }
}

/// Conversation state kept per mock session id, so resuming within one
/// driver instance sees every turn (the token alone holds the history as of
/// when it was issued), plus the latest epoch (open number) of each.
#[derive(Debug, Default)]
pub(crate) struct Store {
    pub sessions: Mutex<HashMap<String, (Vec<HistoryEntry>, u64)>>,
    pub next_session: AtomicU64,
    pub namespace: String,
}

impl Store {
    pub(crate) fn save(&self, id: &str, history: &[HistoryEntry], epoch: u64) {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.to_owned(), (history.to_vec(), epoch));
    }

    fn new_session_id(&self) -> String {
        let n = self.next_session.fetch_add(1, Ordering::Relaxed) + 1;
        format!("{}-{n}", self.namespace)
    }
}

/// The mock driver. See the module documentation.
///
/// Session ids are `<namespace>-<n>`; a turn id is
/// `<session>.<epoch>.<n>`, where the epoch counts the opens of that session
/// (carried in the resume token), so ids stay unique across resumes and
/// forks. [`MockDriver::new`] picks a random namespace so a restarted server
/// never reuses a session id; [`MockDriver::with_namespace`] fixes it for
/// byte-for-byte reproducible transcripts.
#[derive(Debug)]
pub struct MockDriver {
    store: Arc<Store>,
}

impl Default for MockDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl MockDriver {
    /// A mock driver with an empty session store and a random namespace.
    pub fn new() -> Self {
        let id = uuid::Uuid::new_v4().simple().to_string();
        Self::with_namespace(&format!("mock-{}", &id[..8]))
    }

    /// A mock driver whose session ids are `<namespace>-1`, `<namespace>-2`,
    /// ... in open order: fully deterministic. Two instances with the same
    /// namespace must not share resume tokens.
    pub fn with_namespace(namespace: &str) -> Self {
        Self {
            store: Arc::new(Store {
                namespace: namespace.to_owned(),
                ..Store::default()
            }),
        }
    }
}

#[async_trait]
impl Driver for MockDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            kind: DriverKind::from(MOCK_KIND),
            name: "Mock".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        let settings = MockSettings::from_agent_settings(&params.agent_settings);
        let settings = match settings {
            Ok(s) => s,
            Err(e) => {
                return ProbeReport {
                    installed: true,
                    message: Some(e.to_string()),
                    ..ProbeReport::default()
                };
            }
        };
        if let Some(p) = settings.probe.clone() {
            return p;
        }
        let caps = settings.capabilities().ok();
        ProbeReport {
            installed: true,
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            authenticated: Some(true),
            billing: None,
            message: None,
            models: vec![
                ModelInfo {
                    id: "mock-small".into(),
                    name: Some("Mock Small".into()),
                    default: true,
                    efforts: vec!["low".into(), "high".into()],
                    context_size: Some(100_000),
                },
                ModelInfo {
                    id: "mock-large".into(),
                    name: Some("Mock Large".into()),
                    default: false,
                    efforts: vec!["low".into(), "high".into()],
                    context_size: Some(1_000_000),
                },
            ],
            config: caps.as_ref().map(|c| c.config.clone()).unwrap_or_default(),
            capabilities: caps,
        }
    }

    async fn open(
        &self,
        params: OpenParams,
        _host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        let settings = MockSettings::from_agent_settings(&params.agent_settings)?;
        if let Some(e) = settings.open_error.clone() {
            return Err(e);
        }
        let caps = settings.capabilities()?;
        let (id, history, epoch) = match &params.resume {
            None => (self.store.new_session_id(), Vec::new(), 1),
            Some(token) => {
                let data: TokenData =
                    serde_json::from_str(&token.0).map_err(|e| DriverError::InvalidParams {
                        message: format!("not a mock resume token: {e}"),
                    })?;
                if !caps.resume && !data.fork {
                    return Err(unsupported("resume"));
                }
                let stored = self
                    .store
                    .sessions
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&data.session)
                    .cloned();
                let (history, stored_epoch) = stored.unwrap_or((data.history, 0));
                (data.session, history, stored_epoch.max(data.epoch) + 1)
            }
        };
        let mut config = params.config.clone();
        if config.model.is_none() {
            config.model = Some("mock-small".into());
        }
        if let Some(mode) = &config.permission_mode
            && !caps.permission_modes.contains(mode)
        {
            config.permission_mode = Some(PermissionMode::Ask);
        }
        let token = TokenData {
            mock: 1,
            session: id.clone(),
            fork: false,
            history: history.clone(),
            epoch,
        };
        self.store.save(&id, &history, epoch);
        let emitter = EventEmitter::new(events);
        emitter
            .ready(ReadyEvent {
                resume_token: caps.resume.then(|| token.token()),
                config: config.clone(),
                capabilities: Some(caps.clone()),
            })
            .await
            .map_err(|e| DriverError::Other {
                code: "internal".into(),
                message: e.to_string(),
            })?;
        let shared = Shared {
            config,
            caps,
            history,
            epoch,
            next_turn: 1,
            forks: 0,
            pending: HashMap::new(),
        };
        Ok(Box::new(MockSession::new(
            id,
            self.store.clone(),
            settings,
            shared,
            emitter,
        )))
    }
}
