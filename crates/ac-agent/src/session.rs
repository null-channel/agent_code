//! [`NativeSession`]: one open native session.

use std::sync::{Arc, Mutex};

use ac_driver_api::lower::{has_images, lower_input};
use ac_driver_api::{DriverSession, EmitError, unsupported};
use ac_protocol::driver::{DriverError, Resolution, ResumeToken};
use ac_protocol::model::{
    Capabilities, ConfigEffect, ConfigOptionKind, ConfigValue, ContentBlock, PermissionMode,
    StopReason,
};
use async_trait::async_trait;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::agent_loop::{Convo, Loop, message_text};
use crate::config::{check_mode, effect_of, parse_effort};
use crate::core::{Core, lock};
use crate::prompt::environment_note;
use crate::store::{Entry, TokenData};
use crate::usage::TurnUsage;

struct RunningTurn {
    task: JoinHandle<()>,
    cancel: CancellationToken,
}

/// One open native session. Created by [`crate::NativeDriver`].
pub struct NativeSession {
    core: Arc<Core>,
    turn: Option<RunningTurn>,
    closed: bool,
    /// The next turn is the first of a new session that may be named (see
    /// `crate::title`).
    may_name: bool,
    /// The title request, while it may still run.
    title: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for NativeSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeSession")
            .field("id", &lock(&self.core.record).id)
            .finish_non_exhaustive()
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

fn crashed() -> DriverError {
    DriverError::Crashed {
        message: "the session is closed".to_owned(),
    }
}

/// User content as model content blocks.
fn to_model_blocks(input: &[ContentBlock]) -> Vec<ac_llm::ContentBlock> {
    let lowered = lower_input(input);
    let mut out = Vec::new();
    for img in lowered.images {
        out.push(ac_llm::ContentBlock::Image {
            media_type: img.media_type,
            data: img.data,
        });
    }
    if !lowered.text.is_empty() || out.is_empty() {
        out.push(ac_llm::ContentBlock::Text { text: lowered.text });
    }
    out
}

impl NativeSession {
    /// `may_name`: the session is new, was not opened with a title, and its
    /// settings do not turn titles off.
    pub(crate) fn new(core: Arc<Core>, may_name: bool) -> Self {
        Self {
            core,
            turn: None,
            closed: false,
            may_name,
            title: None,
        }
    }

    /// The session's id in the state directory (stable across resumes).
    pub fn id(&self) -> String {
        lock(&self.core.record).id.clone()
    }

    async fn check_alive(&self) -> Result<(), DriverError> {
        if self.closed || self.core.emitter.is_dead().await {
            return Err(crashed());
        }
        Ok(())
    }

    async fn turn_running(&self) -> bool {
        self.core.emitter.current_turn().await.is_some()
    }

    /// Stops the running turn, if any, and waits for it to end.
    async fn stop_turn(&mut self) {
        if let Some(turn) = self.turn.take() {
            turn.cancel.cancel();
            let _ = turn.task.await;
        }
    }

    fn check_config(&self, key: &str, value: &ConfigValue) -> Result<(), DriverError> {
        if key == "permission_mode" {
            if self.core.questions_only {
                return Err(unsupported("permission_mode"));
            }
            let Some(mode) = value.as_str() else {
                return Err(invalid_params("`permission_mode` takes a string".into()));
            };
            return check_mode(&PermissionMode::parse(mode))
                .map_err(|_| unsupported("permission_mode"));
        }
        if key == "model" && self.core.settings.provider.is_some() {
            let model = value
                .as_str()
                .ok_or_else(|| invalid_params("`model` takes a string".into()))?;
            return self
                .core
                .resolve_model(model)
                .map(|_| ())
                .map_err(|e| invalid_params(e.to_string()));
        }
        let caps = lock(&self.core.caps).clone();
        let Some(option) = caps.config.iter().find(|o| o.key == key) else {
            return Err(unsupported("config"));
        };
        let fits = match option.kind {
            ConfigOptionKind::Select => option.choices.iter().any(|c| &c.value == value),
            _ => false,
        };
        if !fits {
            return Err(invalid_params(format!("value not allowed for `{key}`")));
        }
        match key {
            "model" => {
                let m = value.as_str().unwrap_or_default();
                self.core
                    .resolve_model(m)
                    .map_err(|e| invalid_params(format!("model `{m}`: {e}")))?;
            }
            "effort" => {
                parse_effort(value.as_str().unwrap_or_default()).map_err(invalid_params)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn check_input(&self, input: &[ContentBlock]) -> Result<(), DriverError> {
        if self.core.settings.provider.is_some() && has_images(input) {
            return Err(unsupported("images"));
        }
        Ok(())
    }

    fn turn_index(&self, turn_id: &str) -> Result<usize, DriverError> {
        lock(&self.core.record)
            .position(turn_id)
            .ok_or_else(|| DriverError::NotFound {
                message: format!("no turn `{turn_id}` in this conversation"),
            })
    }
}

/// The work of one turn, in the background.
async fn run_turn(core: Arc<Core>, cancel: CancellationToken) {
    let config = core.config();
    let model = config.model.clone().unwrap_or_default();
    let effort = config.effort.as_deref().and_then(|e| parse_effort(e).ok());
    let usage = Arc::new(Mutex::new(TurnUsage::new()));
    let task = lock(&core.record).turn_prompt().map(message_text);
    let mut lp = Loop {
        core: Arc::clone(&core),
        convo: Convo::Session,
        model,
        effort,
        system: core.system.clone(),
        agent_rules: core.settings.permissions.clone(),
        inherited_rules: Vec::new(),
        mode_request: None,
        mcp_servers: None,
        subagents: core.subagents.clone(),
        parent: None,
        cancel,
        usage: Arc::clone(&usage),
        steerable: true,
        depth: 0,
        plan_item: tokio::sync::Mutex::new(None),
        force_compact: false,
        task,
        last_size: None,
    };
    let end = lp.run().await;
    // A turn that ends normally closed steering when it last checked for
    // it. Any other end closes it here: steering accepted before this
    // point is kept for the next turn, and none is accepted after it.
    lock(&core.steer).closed = true;
    lp.finish().await;
    let report = lock(&usage).report();
    let (stop, error) = match end.stop {
        StopReason::Error => (StopReason::Error, end.error),
        other => (other, None),
    };
    let _ = core.emitter.turn_completed(stop, Some(report), error).await;
}

#[async_trait]
impl DriverSession for NativeSession {
    fn capabilities(&self) -> Capabilities {
        lock(&self.core.caps).clone()
    }

    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.check_alive().await?;
        if self.turn_running().await {
            return Err(invalid_state("a turn is already running"));
        }
        if let Some(t) = self.turn.take() {
            let _ = t.task.await;
        }
        self.check_input(&input)?;
        let mut blocks = to_model_blocks(&input);
        let turn_id = uuid::Uuid::new_v4().simple().to_string();
        // Steering opens before the turn shows as running; anything
        // accepted from here on goes into this turn's prompt or later.
        lock(&self.core.steer).closed = false;
        self.core
            .emitter
            .turn_started(&turn_id)
            .await
            .map_err(|e| match e {
                EmitError::Closed => crashed(),
                EmitError::Invalid(m) => invalid_state(&m),
            })?;
        if !self.core.questions_only && lock(&self.core.record).history().is_empty() {
            blocks.insert(
                0,
                ac_llm::ContentBlock::Text {
                    text: environment_note(),
                },
            );
        }
        let prompt = {
            let mut steer = lock(&self.core.steer);
            let mut all = std::mem::take(&mut steer.blocks);
            all.extend(blocks);
            ac_llm::Message::user(all)
        };
        self.core
            .commit(vec![
                Entry::Turn {
                    id: turn_id.clone(),
                },
                Entry::Message { message: prompt },
            ])
            .await;
        let cancel = CancellationToken::new();
        let task = tokio::spawn(run_turn(Arc::clone(&self.core), cancel.clone()));
        self.turn = Some(RunningTurn { task, cancel });
        // The title request runs beside the first turn, once it has started.
        if std::mem::take(&mut self.may_name) {
            self.title = crate::title::start(&self.core, &input);
        }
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
            let mut pending = lock(&self.core.pending);
            let Some(p) = pending.get(request_id) else {
                return Err(not_found());
            };
            let fits = match (&resolution, &p.options) {
                (Resolution::Option(o), Some(ids)) => ids.contains(&o.option_id),
                (Resolution::Option(_), None) | (Resolution::Answers(_), Some(_)) => false,
                _ => true,
            };
            if !fits {
                return Err(invalid_params(format!(
                    "the resolution does not fit request `{request_id}`"
                )));
            }
            pending.remove(request_id)
        };
        let Some(pending) = pending else {
            return Err(not_found());
        };
        self.core.emitter.request_resolved(request_id).await;
        pending.tx.send(resolution).map_err(|_| not_found())
    }

    async fn set_config(
        &mut self,
        key: &str,
        value: ConfigValue,
    ) -> Result<ConfigEffect, DriverError> {
        self.check_alive().await?;
        self.check_config(key, &value)?;
        let mut config = self.core.config();
        if !config.set(key, value) {
            return Err(invalid_params(format!("wrong value type for `{key}`")));
        }
        self.core.commit(vec![Entry::Config { config }]).await;
        Ok(effect_of(key))
    }

    async fn close(mut self: Box<Self>) -> Result<(), DriverError> {
        if let Some(t) = self.title.take() {
            t.abort();
            let _ = t.await;
        }
        self.stop_turn().await;
        if !self.closed {
            self.closed = true;
            self.core.emitter.close().await;
            self.core.close_log().await;
            self.core.mcp.shutdown().await;
        }
        Ok(())
    }

    async fn steer(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.check_alive().await?;
        if !self.turn_running().await {
            return Err(invalid_state("no turn is running"));
        }
        self.check_input(&input)?;
        let mut steer = lock(&self.core.steer);
        if steer.closed {
            return Err(invalid_state("the turn is completing"));
        }
        steer.blocks.extend(to_model_blocks(&input));
        Ok(())
    }

    async fn fork(&mut self, at: Option<&str>) -> Result<ResumeToken, DriverError> {
        self.check_alive().await?;
        if self.turn_running().await {
            return Err(invalid_state("cannot fork while a turn runs"));
        }
        let idx = match at {
            Some(t) if lock(&self.core.record).rewound.iter().any(|r| r == t) => {
                return Err(invalid_state(&format!(
                    "turn `{t}` was rewound; fork at a turn still in the conversation"
                )));
            }
            Some(t) => Some(self.turn_index(t)?),
            None => lock(&self.core.record).turns.len().checked_sub(1),
        };
        let id = uuid::Uuid::new_v4().simple().to_string();
        let record = {
            let rec = lock(&self.core.record);
            match idx {
                Some(i) => rec.fork_through(i, id.clone()),
                None => crate::store::SessionRecord::new(id.clone(), rec.config.clone()),
            }
        };
        self.core
            .driver
            .sessions
            .create(&record)
            .await
            .map_err(|e| DriverError::Other {
                code: "internal".into(),
                message: format!("saving the fork: {e}"),
            })?;
        Ok(TokenData::token(&id))
    }

    async fn rewind(&mut self, to: &str) -> Result<(), DriverError> {
        self.check_alive().await?;
        if self.turn_running().await {
            return Err(invalid_state("cannot rewind while a turn runs"));
        }
        self.turn_index(to)?;
        self.core
            .commit(vec![Entry::Rewind {
                turn: to.to_owned(),
            }])
            .await;
        Ok(())
    }
}

impl Drop for NativeSession {
    fn drop(&mut self) {
        if let Some(t) = self.title.take() {
            t.abort();
        }
        if let Some(t) = self.turn.take() {
            t.cancel.cancel();
            // Dropping the turn's future stops its tools (their processes
            // are killed on drop) and sends nothing further.
            t.task.abort();
        }
        // Release the session for another open now when the log is free;
        // otherwise it goes when the turn's task lets go of the core.
        if let Ok(mut log) = self.core.log.try_lock() {
            log.take();
        }
    }
}
