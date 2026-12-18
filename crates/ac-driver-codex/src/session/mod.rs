//! [`CodexSession`]: one Codex thread on its own app-server.

mod async_questions;
mod pump;
pub(crate) mod state;
mod subagents;

use std::sync::Arc;

use ac_driver_api::lower::{has_images, lower_input};
use ac_driver_api::{DriverSession, unsupported};
use ac_protocol::driver::{DriverError, Resolution, ResumeToken};
use ac_protocol::model::{
    Capabilities, ConfigEffect, ConfigValue, ContentBlock, PermissionMode, StopReason,
};
use async_trait::async_trait;
use serde_json::json;
use tokio::sync::mpsc;

use crate::config::{find_model, policy_for};
use crate::requests;
use crate::rpc::{AbortOnDrop, Inbound, RpcError};
use crate::token::SessionToken;
use crate::wire::client::{
    ThreadForkParams, ThreadOpenResponse, ThreadRevertParams, TurnInterruptParams, TurnStartParams,
    TurnStartResponse, TurnSteerParams, UserInput,
};
use crate::wire::{INVALID_PARAMS, INVALID_REQUEST};
pub(crate) use state::{Shared, State};

/// An open Codex session. Dropping it stops the app-server.
pub struct CodexSession {
    shared: Arc<Shared>,
    _pump: AbortOnDrop,
}

impl std::fmt::Debug for CodexSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexSession")
            .field("thread_id", &self.shared.thread_id)
            .finish_non_exhaustive()
    }
}

impl CodexSession {
    /// Starts the pump. Call after `ready` was sent.
    pub(crate) fn start(shared: Arc<Shared>, inbound: mpsc::UnboundedReceiver<Inbound>) -> Self {
        let pump = tokio::spawn(pump::run(shared.clone(), inbound));
        Self {
            shared,
            _pump: AbortOnDrop(pump),
        }
    }

    /// The Codex thread id.
    pub fn thread_id(&self) -> &str {
        &self.shared.thread_id
    }
}

impl Drop for CodexSession {
    fn drop(&mut self) {
        self.shared.kill();
    }
}

/// Lowers user input for `turn/start` and `turn/steer`: text with the
/// default rendering, images as `data:` URLs.
pub(crate) fn user_input(blocks: &[ContentBlock]) -> Vec<UserInput> {
    let lowered = lower_input(blocks);
    let mut out = Vec::new();
    if !lowered.text.is_empty() {
        out.push(UserInput::Text { text: lowered.text });
    }
    for img in lowered.images {
        out.push(UserInput::Image {
            url: format!("data:{};base64,{}", img.media_type, img.data),
        });
    }
    out
}

fn not_found(message: String) -> DriverError {
    DriverError::NotFound { message }
}

/// True for the app-server's "that is not a valid request" errors, which
/// for fork and revert mean an unknown turn.
fn refused(e: &RpcError) -> bool {
    matches!(e, RpcError::Server(o) if o.code == INVALID_REQUEST || o.code == INVALID_PARAMS)
}

impl CodexSession {
    fn check_images(st: &State, input: &[ContentBlock]) -> Result<(), DriverError> {
        if has_images(input) && !st.caps.images {
            return Err(unsupported("images"));
        }
        Ok(())
    }
}

// Keep the turn lock through the RPC so a late answer cannot steer the next turn.
async fn steer_turn(
    sh: &Shared,
    st: &mut State,
    input: &[ContentBlock],
) -> Result<(), DriverError> {
    let Some(turn_id) = st.turn.clone() else {
        return Err(DriverError::InvalidState {
            message: "no turn is running".into(),
        });
    };
    CodexSession::check_images(st, input)?;
    let params = TurnSteerParams {
        thread_id: sh.thread_id.clone(),
        input: user_input(input),
        expected_turn_id: turn_id,
    };
    match sh.rpc.call_value("turn/steer", &params).await {
        Ok(_) => Ok(()),
        Err(e @ RpcError::Server(_)) => Err(DriverError::InvalidState {
            message: e.to_string(),
        }),
        Err(e) => Err(sh.call_failed(st, "turn/steer", e).await),
    }
}

#[async_trait]
impl DriverSession for CodexSession {
    fn capabilities(&self) -> Capabilities {
        self.shared.caps()
    }

    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        let sh = &self.shared;
        let mut st = sh.state.lock().await;
        st.check_alive()?;
        if let Some(t) = &st.turn {
            return Err(DriverError::InvalidState {
                message: format!("turn `{t}` is still running"),
            });
        }
        Self::check_images(&st, &input)?;
        let policy = st.config.permission_mode.as_ref().and_then(policy_for);
        let params = TurnStartParams {
            thread_id: sh.thread_id.clone(),
            input: user_input(&input),
            model: st.config.model.clone(),
            effort: st.config.effort.clone(),
            approval_policy: policy.map(|p| p.approval.to_owned()),
            sandbox_policy: policy.map(|p| p.sandbox_policy()),
            output_schema: None,
        };
        let resp: TurnStartResponse = match sh.rpc.call("turn/start", &params).await {
            Ok(r) => r,
            Err(e) => return Err(sh.call_failed(&mut st, "turn/start", e).await),
        };
        let turn_id = if resp.turn.id.is_empty() {
            sh.emitter.next_id("turn")
        } else {
            resp.turn.id
        };
        if let Err(e) = sh.emitter.turn_started(&turn_id).await {
            return Err(sh.emit_failed(&mut st, e));
        }
        st.turn = Some(turn_id.clone());
        st.turns.push(turn_id);
        st.turn_error = None;
        st.usage.turn_started();
        if let Some(prompt) = st.titling.first_turn(&input) {
            crate::title::start(sh, &st, prompt);
        }
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<(), DriverError> {
        let sh = &self.shared;
        let mut st = sh.state.lock().await;
        if st.dead || st.closed {
            return Ok(());
        }
        let Some(turn_id) = st.turn.clone() else {
            return Ok(());
        };
        let params = TurnInterruptParams {
            thread_id: sh.thread_id.clone(),
            turn_id,
        };
        match sh.rpc.call_value("turn/interrupt", &params).await {
            Ok(_) => Ok(()),
            // The turn ended on its own meanwhile.
            Err(RpcError::Server(_)) => Ok(()),
            Err(e) => Err(sh.call_failed(&mut st, "turn/interrupt", e).await),
        }
    }

    async fn resolve_request(
        &mut self,
        request_id: &str,
        resolution: Resolution,
    ) -> Result<(), DriverError> {
        let sh = &self.shared;
        let mut st = sh.state.lock().await;
        st.check_alive()?;
        let missing = || not_found(format!("request `{request_id}` is not open"));
        if let Some(prompt) = st.async_questions.get(request_id) {
            if !sh.emitter.is_request_open(request_id).await {
                return Err(missing());
            }
            if let Some(text) = async_questions::reply(prompt, &resolution)? {
                steer_turn(sh, &mut st, &[ContentBlock::text(text)]).await?;
            }
            sh.emitter.request_resolved(request_id).await;
            st.async_questions.remove(request_id);
            return Ok(());
        }
        let Some(open) = st.requests.get(request_id).cloned() else {
            return Err(missing());
        };
        if !sh.emitter.is_request_open(request_id).await {
            st.requests.remove(request_id);
            return Err(missing());
        }
        let answer = requests::answer(&open.answerer, &resolution)?;
        sh.rpc.respond(&open.codex_id, Ok(&answer));
        sh.emitter.request_resolved(request_id).await;
        st.requests.remove(request_id);
        st.by_codex.remove(&open.codex_id);
        Ok(())
    }

    async fn set_config(
        &mut self,
        key: &str,
        value: ConfigValue,
    ) -> Result<ConfigEffect, DriverError> {
        let sh = &self.shared;
        let mut st = sh.state.lock().await;
        st.check_alive()?;
        let text = |v: &ConfigValue| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| DriverError::InvalidParams {
                    message: format!("`{key}` takes a string"),
                })
        };
        match key {
            "model" => {
                let model = text(&value)?;
                if !st.models.is_empty() && find_model(&st.models, &model).is_none() {
                    return Err(DriverError::InvalidParams {
                        message: format!("unknown model `{model}`"),
                    });
                }
                st.config.model = Some(model);
                let caps = state::capabilities(&st.models, st.config.model.as_deref());
                let mut others_changed = false;
                // Keep the effort only if the new model takes it.
                let efforts: Vec<String> = st
                    .config
                    .model
                    .as_deref()
                    .and_then(|m| find_model(&st.models, m))
                    .map(|m| {
                        m.supported_reasoning_efforts
                            .iter()
                            .map(|e| e.reasoning_effort.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(e) = &st.config.effort
                    && !efforts.is_empty()
                    && !efforts.contains(e)
                {
                    st.config.effort = None;
                    others_changed = true;
                }
                if caps != st.caps || others_changed {
                    let changed_caps = (caps != st.caps).then(|| caps.clone());
                    sh.set_caps(caps.clone());
                    st.caps = caps;
                    let config = st.config.clone();
                    if let Err(e) = sh.emitter.config_changed(config, changed_caps).await {
                        return Err(sh.emit_failed(&mut st, e));
                    }
                }
                Ok(ConfigEffect::NextTurn)
            }
            "effort" => {
                let effort = text(&value)?;
                let allowed: Vec<String> = st
                    .caps
                    .config
                    .iter()
                    .find(|o| o.key == "effort")
                    .map(|o| {
                        o.choices
                            .iter()
                            .filter_map(|c| c.value.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                if !allowed.is_empty() && !allowed.contains(&effort) {
                    return Err(DriverError::InvalidParams {
                        message: format!("effort `{effort}` is not offered by this model"),
                    });
                }
                st.config.effort = Some(effort);
                Ok(ConfigEffect::NextTurn)
            }
            "permission_mode" => {
                let mode = PermissionMode::parse(&text(&value)?);
                if !st.caps.permission_modes.contains(&mode) || policy_for(&mode).is_none() {
                    return Err(unsupported("permission_mode"));
                }
                st.config.permission_mode = Some(mode);
                Ok(ConfigEffect::NextTurn)
            }
            _ => Err(unsupported("config")),
        }
    }

    async fn close(self: Box<Self>) -> Result<(), DriverError> {
        let sh = &self.shared;
        let mut st = sh.state.lock().await;
        if !st.closed && !st.dead && st.turn.is_some() {
            // End the turn as an interrupt would; the app-server is stopped
            // right after, so it is not asked.
            let usage = st.usage.turn_completed();
            let _ = sh
                .emitter
                .turn_completed(StopReason::Interrupted, usage, None)
                .await;
            st.end_turn();
        }
        st.closed = true;
        sh.emitter.close().await;
        sh.kill();
        Ok(())
    }

    async fn steer(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        let sh = &self.shared;
        let mut st = sh.state.lock().await;
        st.check_alive()?;
        steer_turn(sh, &mut st, &input).await
    }

    async fn fork(&mut self, at: Option<&str>) -> Result<ResumeToken, DriverError> {
        let sh = &self.shared;
        let mut st = sh.state.lock().await;
        st.check_alive()?;
        if st.turn.is_some() {
            return Err(DriverError::InvalidState {
                message: "a turn is running".into(),
            });
        }
        if let Some(t) = at
            && st.rewound.contains(t)
        {
            return Err(DriverError::InvalidState {
                message: format!("turn `{t}` was rewound"),
            });
        }
        let last = match at {
            Some(t) => Some(t.to_owned()),
            None => st
                .turns
                .iter()
                .rev()
                .find(|t| !st.rewound.contains(*t))
                .cloned(),
        };
        let params = ThreadForkParams {
            thread_id: sh.thread_id.clone(),
            last_turn_id: last,
        };
        let resp: ThreadOpenResponse = match sh.rpc.call("thread/fork", &params).await {
            Ok(r) => r,
            Err(e) if refused(&e) => {
                return Err(not_found(format!(
                    "cannot fork at `{}`: {e}",
                    at.unwrap_or("latest")
                )));
            }
            Err(e) => return Err(sh.call_failed(&mut st, "thread/fork", e).await),
        };
        // This connection does not run the fork; stop its events.
        let _ = sh
            .rpc
            .call_value("thread/unsubscribe", &json!({"threadId": resp.thread.id}))
            .await;
        Ok(SessionToken::new(&resp.thread.id).encode())
    }

    async fn rewind(&mut self, to: &str) -> Result<(), DriverError> {
        let sh = &self.shared;
        let mut st = sh.state.lock().await;
        st.check_alive()?;
        if st.turn.is_some() {
            return Err(DriverError::InvalidState {
                message: "a turn is running".into(),
            });
        }
        if st.rewound.contains(to) {
            return Err(not_found(format!("turn `{to}` was already rewound")));
        }
        let params = ThreadRevertParams {
            thread_id: sh.thread_id.clone(),
            before_turn_id: to.to_owned(),
        };
        match sh.rpc.call_value("thread/revert", &params).await {
            Ok(_) => {}
            Err(e) if refused(&e) => {
                return Err(not_found(format!("cannot rewind to `{to}`: {e}")));
            }
            Err(e) => return Err(sh.call_failed(&mut st, "thread/revert", e).await),
        }
        // `to` and every later turn are gone. A turn from before this
        // driver session is older than all of ours.
        let from = st.turns.iter().position(|t| t == to).unwrap_or(0);
        let gone: Vec<String> = st.turns[from..].to_vec();
        st.rewound.extend(gone);
        st.rewound.insert(to.to_owned());
        Ok(())
    }
}
