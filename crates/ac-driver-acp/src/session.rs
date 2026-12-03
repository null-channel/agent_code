//! [`AcpSession`]: one open ACP session.

use std::sync::Arc;

use ac_driver_api::DriverSession;
use ac_protocol::driver::{DriverError, Resolution};
use ac_protocol::model::{Capabilities, ConfigEffect, ConfigValue, ContentBlock};
use agent_client_protocol::v1::schema as acp;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::config::{OptValue, SetPlan};
use crate::rpc::RpcError;
use crate::state::{Inner, Phase};
use crate::{requests, turn};

/// An open session with an ACP agent. Dropping it stops the agent.
pub struct AcpSession {
    pub(crate) inner: Arc<Inner>,
}

impl std::fmt::Debug for AcpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpSession")
            .field("session_id", &self.inner.session_id())
            .finish_non_exhaustive()
    }
}

impl Drop for AcpSession {
    fn drop(&mut self) {
        self.inner.shutdown();
    }
}

/// Maps a failed call to the agent to a driver error.
pub(crate) async fn rpc_error(inner: &Inner, e: RpcError) -> DriverError {
    match e {
        RpcError::Closed => inner.crashed("the agent exited").await,
        RpcError::Timeout(m) => DriverError::Agent {
            message: format!("the agent did not answer `{m}` in time"),
        },
        RpcError::Remote(e) if e.code.0 == -32602 => {
            DriverError::InvalidParams { message: e.message }
        }
        RpcError::Remote(e) => DriverError::Agent { message: e.message },
        RpcError::Encode(m) | RpcError::BadResult(m) => DriverError::Other {
            code: "internal".into(),
            message: m,
        },
    }
}

/// Sends a config change to the agent and records what it accepted.
pub(crate) async fn apply_plan(inner: &Inner, plan: &SetPlan) -> Result<(), DriverError> {
    let session_id = inner.session_id();
    let timeout = Some(inner.settings.request_timeout);
    match plan {
        SetPlan::Mode { mode_id } => {
            let req = acp::SetSessionModeRequest::new(session_id, mode_id.clone());
            if let Err(e) = inner.conn.request("session/set_mode", &req, timeout).await {
                return Err(rpc_error(inner, e).await);
            }
            inner.st().config.set_value(plan);
        }
        SetPlan::Option { config_id, value } => {
            let mut params = json!({"sessionId": session_id, "configId": config_id});
            match value {
                OptValue::Select(v) => params["value"] = Value::from(v.clone()),
                OptValue::Bool(b) => {
                    params["type"] = Value::from("boolean");
                    params["value"] = Value::from(*b);
                }
            }
            let resp: acp::SetSessionConfigOptionResponse = match inner
                .conn
                .request_typed("session/set_config_option", &params, timeout)
                .await
            {
                Ok(r) => r,
                Err(e) => return Err(rpc_error(inner, e).await),
            };
            let mut st = inner.st();
            if resp.config_options.is_empty() {
                st.config.set_value(plan);
            } else {
                st.config.replace_options(&resp.config_options);
            }
        }
    }
    Ok(())
}

#[async_trait]
impl DriverSession for AcpSession {
    fn capabilities(&self) -> Capabilities {
        self.inner.st().caps.clone()
    }

    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        turn::start(&self.inner, input).await
    }

    async fn interrupt(&mut self) -> Result<(), DriverError> {
        turn::interrupt(&self.inner).await
    }

    async fn resolve_request(
        &mut self,
        request_id: &str,
        resolution: Resolution,
    ) -> Result<(), DriverError> {
        requests::resolve(&self.inner, request_id, resolution).await
    }

    async fn set_config(
        &mut self,
        key: &str,
        value: ConfigValue,
    ) -> Result<ConfigEffect, DriverError> {
        let inner = &self.inner;
        if *inner.lifecycle.lock().await != Phase::Ready {
            return Err(inner.crashed("the agent is no longer running").await);
        }
        let (plan, before) = {
            let st = inner.st();
            (st.config.resolve_set(key, &value)?, st.session_config())
        };
        apply_plan(inner, &plan).await?;
        // Announce only what changed beyond the key that was set.
        let (after, caps_changed, running) = {
            let mut st = inner.st();
            let caps_changed = st.refresh_config_caps();
            (st.session_config(), caps_changed, st.turn.is_some())
        };
        let mut expected = before;
        match key {
            "model" => expected.model = value.as_str().map(str::to_owned),
            "effort" => expected.effort = value.as_str().map(str::to_owned),
            "permission_mode" => expected.permission_mode = after.permission_mode.clone(),
            other => {
                expected.options.insert(other.to_owned(), value.clone());
            }
        }
        if caps_changed || expected != after {
            let caps = caps_changed.then(|| inner.st().caps.clone());
            if let Err(e) = inner.emitter.config_changed(after, caps).await {
                tracing::debug!("config_changed not sent: {e}");
            }
        }
        Ok(if running {
            ConfigEffect::NextTurn
        } else {
            ConfigEffect::Immediate
        })
    }

    async fn close(self: Box<Self>) -> Result<(), DriverError> {
        turn::close(&self.inner).await
    }
}
