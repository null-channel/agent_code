//! [`MockSession`]: one open mock session.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::driver::{DriverError, Resolution, ResumeToken};
use ac_protocol::model::{
    Capabilities, ConfigChoice, ConfigEffect, ConfigOptionKind, ConfigValue, ContentBlock,
    PermissionMode, Rewind, SessionConfig,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::runner::Runner;
use super::script::{Selection, Step, select};
use super::{MockSettings, Store, TokenData, library};
use crate::driver::{DriverSession, unsupported};
use crate::emit::EventEmitter;
use crate::lower::{has_images, lower_input};

/// One turn of the conversation, as the mock remembers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HistoryEntry {
    pub turn_id: String,
    pub prompt: String,
}

/// A request waiting for its resolution.
pub(crate) struct Pending {
    pub tx: oneshot::Sender<Resolution>,
    /// The option ids of a permission request; `None` for a question.
    pub options: Option<Vec<String>>,
}

/// State shared between the session and its running turn.
pub(crate) struct Shared {
    pub config: SessionConfig,
    pub caps: Capabilities,
    pub history: Vec<HistoryEntry>,
    /// Which open of this session this is.
    pub epoch: u64,
    /// The next turn number within this open.
    pub next_turn: u64,
    /// Forks made by this open.
    pub forks: u64,
    pub pending: HashMap<String, Pending>,
}

struct RunningTurn {
    task: JoinHandle<()>,
    cancel: CancellationToken,
    steer: mpsc::UnboundedSender<String>,
}

/// One open mock session. Created by [`super::MockDriver`].
pub struct MockSession {
    id: String,
    store: Arc<Store>,
    settings: MockSettings,
    shared: Arc<Mutex<Shared>>,
    emitter: EventEmitter,
    turn: Option<RunningTurn>,
}

impl std::fmt::Debug for MockSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockSession")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

fn crashed() -> DriverError {
    DriverError::Crashed {
        message: "the mock session died".to_owned(),
    }
}

fn invalid_state(message: &str) -> DriverError {
    DriverError::InvalidState {
        message: message.to_owned(),
    }
}

fn invalid_params(message: String) -> DriverError {
    DriverError::InvalidParams { message }
}

impl MockSession {
    pub(super) fn new(
        id: String,
        store: Arc<Store>,
        settings: MockSettings,
        shared: Shared,
        emitter: EventEmitter,
    ) -> Self {
        Self {
            id,
            store,
            settings,
            shared: Arc::new(Mutex::new(shared)),
            emitter,
            turn: None,
        }
    }

    /// The mock's session id (stable across resumes).
    pub fn id(&self) -> &str {
        &self.id
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn persist(&self) {
        let s = self.lock();
        self.store.save(&self.id, &s.history, s.epoch);
    }

    async fn check_alive(&self) -> Result<(), DriverError> {
        if self.emitter.is_dead().await {
            return Err(crashed());
        }
        Ok(())
    }

    async fn turn_running(&self) -> bool {
        self.emitter.current_turn().await.is_some()
    }

    /// Picks the steps for a prompt; `Err` is a message to fail the turn.
    fn script_for(&self, selection: Selection) -> Result<Vec<Step>, String> {
        let script = match selection {
            Selection::Inline(s) => s,
            Selection::Invalid(e) => return Err(format!("invalid inline mock script: {e}")),
            Selection::Named(name) => self.named(&name)?,
            Selection::Default => {
                let name = self.settings.script.as_deref().unwrap_or("plain");
                self.named(name)?
            }
        };
        let caps = self.lock().caps.clone();
        if let Some(missing) = script
            .requires
            .iter()
            .find(|c| !library::declares(&caps, c))
        {
            return Err(format!(
                "this mock script needs the `{missing}` capability, which this agent does \
                 not declare"
            ));
        }
        Ok(script.steps)
    }

    fn named(&self, name: &str) -> Result<super::Script, String> {
        if let Some(s) = self.settings.scripts.get(name) {
            return Ok(s.clone());
        }
        library::get(name).ok_or_else(|| {
            let mut known: Vec<String> = self.settings.scripts.keys().cloned().collect();
            known.extend(library::names().iter().map(|s| (*s).to_owned()));
            format!("unknown mock script `{name}`; known: {}", known.join(", "))
        })
    }

    /// Stops the running turn, if any, and waits for it to end.
    async fn stop_turn(&mut self) {
        if let Some(turn) = self.turn.take() {
            turn.cancel.cancel();
            let _ = turn.task.await;
        }
    }

    fn history_text(history: &[HistoryEntry]) -> String {
        if history.is_empty() {
            return "(no earlier turns)".to_owned();
        }
        history
            .iter()
            .enumerate()
            .map(|(i, h)| format!("{}. {}", i + 1, h.prompt))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn position(&self, turn_id: &str) -> Result<usize, DriverError> {
        self.lock()
            .history
            .iter()
            .position(|h| h.turn_id == turn_id)
            .ok_or_else(|| DriverError::NotFound {
                message: format!("no turn `{turn_id}` in this conversation"),
            })
    }

    fn check_config(&self, key: &str, value: &ConfigValue) -> Result<(), DriverError> {
        let caps = self.lock().caps.clone();
        if key == "permission_mode" {
            let Some(mode) = value.as_str() else {
                return Err(invalid_params("`permission_mode` takes a string".into()));
            };
            if !caps.permission_modes.contains(&PermissionMode::parse(mode)) {
                return Err(unsupported("permission_mode"));
            }
            return Ok(());
        }
        let Some(option) = caps.config.iter().find(|o| o.key == key) else {
            return Err(unsupported("config"));
        };
        let fits = match option.kind {
            ConfigOptionKind::Select => option
                .choices
                .iter()
                .any(|c: &ConfigChoice| &c.value == value),
            ConfigOptionKind::Boolean => value.as_bool().is_some(),
            ConfigOptionKind::Number => value.as_f64().is_some(),
            ConfigOptionKind::Text => value.as_str().is_some(),
            _ => true,
        };
        if !fits {
            return Err(invalid_params(format!("value not allowed for `{key}`")));
        }
        Ok(())
    }
}

#[async_trait]
impl DriverSession for MockSession {
    fn capabilities(&self) -> Capabilities {
        self.lock().caps.clone()
    }

    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.check_alive().await?;
        if self.turn_running().await {
            return Err(invalid_state("a turn is already running"));
        }
        if has_images(&input) && !self.lock().caps.images {
            return Err(unsupported("images"));
        }
        let lowered = lower_input(&input);
        let (selection, mut prompt) = select(&lowered.text);
        if !lowered.images.is_empty() {
            prompt.push_str(&format!(" [{} image(s)]", lowered.images.len()));
        }
        let steps = self.script_for(selection);
        let (turn_id, history) = {
            let mut s = self.lock();
            let turn_id = format!("{}.{}.{}", self.id, s.epoch, s.next_turn);
            s.next_turn += 1;
            (turn_id, Self::history_text(&s.history))
        };
        self.emitter
            .turn_started(&turn_id)
            .await
            .map_err(|e| match e {
                crate::emit::EmitError::Closed => crashed(),
                crate::emit::EmitError::Invalid(m) => invalid_state(&m),
            })?;
        self.lock().history.push(HistoryEntry {
            turn_id: turn_id.clone(),
            prompt: prompt.clone(),
        });
        self.persist();
        let cancel = CancellationToken::new();
        let (steer_tx, steer_rx) = mpsc::unbounded_channel();
        let runner = Runner {
            emitter: self.emitter.clone(),
            shared: self.shared.clone(),
            cancel: cancel.clone(),
            steer: steer_rx,
            turn_id,
            prompt,
            history,
            resolution: String::new(),
        };
        let task = tokio::spawn(runner.run(steps));
        self.turn = Some(RunningTurn {
            task,
            cancel,
            steer: steer_tx,
        });
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<(), DriverError> {
        self.stop_turn().await;
        Ok(())
    }

    async fn resolve_request(
        &mut self,
        request_id: &str,
        resolution: Resolution,
    ) -> Result<(), DriverError> {
        let not_found = || DriverError::NotFound {
            message: format!("request `{request_id}` is not open"),
        };
        let pending = {
            let mut s = self.lock();
            let Some(p) = s.pending.get(request_id) else {
                return Err(not_found());
            };
            let fits = match (&resolution, &p.options) {
                (Resolution::Option(o), Some(ids)) => ids.contains(&o.option_id),
                (Resolution::Option(_), None) | (Resolution::Answers(_), Some(_)) => false,
                _ => true,
            };
            if !fits {
                return Err(invalid_params(format!(
                    "resolution does not fit request `{request_id}`"
                )));
            }
            s.pending.remove(request_id)
        };
        let Some(pending) = pending else {
            return Err(not_found());
        };
        self.emitter.request_resolved(request_id).await;
        pending.tx.send(resolution).map_err(|_| not_found())
    }

    async fn set_config(
        &mut self,
        key: &str,
        value: ConfigValue,
    ) -> Result<ConfigEffect, DriverError> {
        self.check_alive().await?;
        self.check_config(key, &value)?;
        if !self.lock().config.set(key, value) {
            return Err(invalid_params(format!("wrong value type for `{key}`")));
        }
        Ok(self
            .settings
            .config_effects
            .get(key)
            .cloned()
            .unwrap_or(match key {
                "model" | "effort" => ConfigEffect::NextTurn,
                _ => ConfigEffect::Immediate,
            }))
    }

    async fn close(mut self: Box<Self>) -> Result<(), DriverError> {
        self.stop_turn().await;
        self.emitter.close().await;
        self.persist();
        Ok(())
    }

    async fn steer(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        if !self.lock().caps.steer {
            return Err(unsupported("steer"));
        }
        self.check_alive().await?;
        if !self.turn_running().await {
            return Err(invalid_state("no turn is running"));
        }
        let text = lower_input(&input).text;
        if let Some(entry) = self.lock().history.last_mut() {
            entry.prompt.push_str(&format!(" [steer: {text}]"));
        }
        self.persist();
        match &self.turn {
            Some(t) => t
                .steer
                .send(text)
                .map_err(|_| invalid_state("no turn is running")),
            None => Err(invalid_state("no turn is running")),
        }
    }

    async fn fork(&mut self, at: Option<&str>) -> Result<ResumeToken, DriverError> {
        if !self.lock().caps.fork {
            return Err(unsupported("fork"));
        }
        self.check_alive().await?;
        if self.turn_running().await {
            return Err(invalid_state("cannot fork while a turn runs"));
        }
        let end = match at {
            Some(t) => self.position(t)? + 1,
            None => self.lock().history.len(),
        };
        let (history, session) = {
            let mut s = self.lock();
            s.forks += 1;
            let session = format!("{}.{}.fork{}", self.id, s.epoch, s.forks);
            (s.history[..end].to_vec(), session)
        };
        self.store.save(&session, &history, 0);
        Ok(TokenData {
            mock: 1,
            session,
            fork: true,
            history,
            epoch: 0,
        }
        .token())
    }

    async fn rewind(&mut self, to: &str) -> Result<(), DriverError> {
        if self.lock().caps.rewind == Rewind::None {
            return Err(unsupported("rewind"));
        }
        self.check_alive().await?;
        if self.turn_running().await {
            return Err(invalid_state("cannot rewind while a turn runs"));
        }
        let idx = self.position(to)?;
        self.lock().history.truncate(idx);
        self.persist();
        Ok(())
    }
}
