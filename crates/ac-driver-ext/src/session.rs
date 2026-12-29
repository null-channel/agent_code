//! [`ExtSession`]: a [`DriverSession`] proxied to a driver process.

use std::sync::Arc;

use ac_driver_api::{DriverSession, unsupported};
use ac_protocol::driver::methods::names;
use ac_protocol::driver::{
    DriverAck, DriverDescriptor, DriverError, DriverForkParams, DriverForkResult,
    DriverResolveParams, DriverRewindParams, DriverSessionParams, DriverSetConfigParams,
    DriverSetConfigResult, DriverTurnInputParams, Resolution, ResumeToken,
};
use ac_protocol::model::{Capabilities, ConfigEffect, ConfigValue, ContentBlock, Rewind};
use async_trait::async_trait;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;

use crate::process::DriverProcess;
use crate::route::{RouteMsg, RouteTx, SessionState};

/// One session on a driver process. Every call names the session's
/// host-chosen id; events arrive through the process's reader.
pub struct ExtSession {
    id: String,
    process: Arc<DriverProcess>,
    route: RouteTx,
    state: Arc<SessionState>,
    closed: bool,
    pub(crate) dedicated: bool,
}

impl std::fmt::Debug for ExtSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtSession")
            .field("id", &self.id)
            .field("driver", &self.process.shared.label)
            .finish_non_exhaustive()
    }
}

impl ExtSession {
    pub(crate) fn new(
        id: String,
        process: Arc<DriverProcess>,
        route: RouteTx,
        state: Arc<SessionState>,
    ) -> Self {
        Self {
            id,
            process,
            route,
            state,
            closed: false,
            dedicated: false,
        }
    }

    /// The driver-side session id the host chose.
    pub fn driver_session_id(&self) -> &str {
        &self.id
    }

    /// What the driver program said about itself in `driver/initialize`.
    pub fn driver_descriptor(&self) -> &DriverDescriptor {
        &self.process.descriptor
    }

    /// The driver process's id, when the OS reported one.
    pub fn pid(&self) -> Option<u32> {
        self.process.shared.pid
    }

    /// Waits until every event queued before now has been sent on the
    /// session's channel.
    async fn barrier(&self) {
        let (tx, rx) = oneshot::channel();
        if self.route.send(RouteMsg::Barrier(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    /// The error for any call once the session or its process is dead.
    fn dead(&self) -> Option<DriverError> {
        self.state.dead().or_else(|| self.process.shared.dead())
    }

    /// Calls a session method, then waits for the events the driver sent
    /// before answering to be on the channel.
    async fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R, DriverError> {
        if let Some(e) = self.dead() {
            return Err(crashed(e));
        }
        let timeout = self.process.shared.opts.request_timeout;
        let r = self.process.shared.call(method, params, timeout).await;
        self.barrier().await;
        r
    }

    fn input(&self, input: Vec<ContentBlock>) -> Result<DriverTurnInputParams, DriverError> {
        if !self.state.caps().images && input.iter().any(|b| matches!(b, ContentBlock::Image(_))) {
            return Err(unsupported("images"));
        }
        Ok(DriverTurnInputParams {
            session_id: self.id.clone(),
            input,
        })
    }

    fn session_params(&self) -> DriverSessionParams {
        DriverSessionParams {
            session_id: self.id.clone(),
        }
    }

    /// Stops routing and the forwarder, after everything queued is sent.
    async fn detach(&mut self) {
        self.process.shared.unregister(&self.id);
        let (tx, rx) = oneshot::channel();
        if self.route.send(RouteMsg::Close(tx)).is_ok() {
            let _ = rx.await;
        }
        self.closed = true;
    }
}

/// Calls after a `fatal` answer `crashed`, whatever killed the session.
fn crashed(e: DriverError) -> DriverError {
    match e {
        DriverError::Crashed { .. } => e,
        other => DriverError::Crashed {
            message: other.to_string(),
        },
    }
}

#[async_trait]
impl DriverSession for ExtSession {
    fn capabilities(&self) -> Capabilities {
        self.state.caps()
    }

    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        let params = self.input(input)?;
        let _: DriverAck = self.call(names::TURN_START, &params).await?;
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<(), DriverError> {
        let _: DriverAck = self
            .call(names::TURN_INTERRUPT, &self.session_params())
            .await?;
        Ok(())
    }

    async fn resolve_request(
        &mut self,
        request_id: &str,
        resolution: Resolution,
    ) -> Result<(), DriverError> {
        let params = DriverResolveParams {
            session_id: self.id.clone(),
            request_id: request_id.to_owned(),
            resolution,
        };
        let _: DriverAck = self.call(names::REQUEST_RESOLVE, &params).await?;
        Ok(())
    }

    async fn set_config(
        &mut self,
        key: &str,
        value: ConfigValue,
    ) -> Result<ConfigEffect, DriverError> {
        let params = DriverSetConfigParams {
            session_id: self.id.clone(),
            key: key.to_owned(),
            value,
        };
        let r: DriverSetConfigResult = self.call(names::SESSION_SET_CONFIG, &params).await?;
        Ok(r.effect)
    }

    async fn close(mut self: Box<Self>) -> Result<(), DriverError> {
        let mut result = Ok(());
        if self.process.shared.dead().is_none() {
            let timeout = self.process.shared.opts.request_timeout;
            let r: Result<DriverAck, _> = self
                .process
                .shared
                .call(names::SESSION_CLOSE, &self.session_params(), timeout)
                .await;
            // Closing a dead session is fine; so is a driver that already
            // forgot a session it ended with `fatal`.
            match r {
                Ok(_) | Err(DriverError::Crashed { .. }) => {}
                Err(_) if self.state.dead().is_some() => {}
                Err(e) => result = Err(e),
            }
        }
        self.detach().await;
        if self.dedicated {
            self.process.shared.shutdown().await;
        }
        result
    }

    async fn steer(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        if !self.state.caps().steer {
            return Err(unsupported("steer"));
        }
        let params = self.input(input)?;
        let _: DriverAck = self.call(names::TURN_STEER, &params).await?;
        Ok(())
    }

    async fn fork(&mut self, at: Option<&str>) -> Result<ResumeToken, DriverError> {
        if !self.state.caps().fork {
            return Err(unsupported("fork"));
        }
        let params = DriverForkParams {
            session_id: self.id.clone(),
            turn_id: at.map(str::to_owned),
        };
        let r: DriverForkResult = self.call(names::SESSION_FORK, &params).await?;
        Ok(r.resume_token)
    }

    async fn rewind(&mut self, to: &str) -> Result<(), DriverError> {
        if self.state.caps().rewind == Rewind::None {
            return Err(unsupported("rewind"));
        }
        let params = DriverRewindParams {
            session_id: self.id.clone(),
            turn_id: to.to_owned(),
        };
        let _: DriverAck = self.call(names::SESSION_REWIND, &params).await?;
        Ok(())
    }
}

impl Drop for ExtSession {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        // Dropped without `close`: stop routing (nothing more is sent) and
        // ask the driver to end the session without waiting. Events already
        // queued for the forwarder are discarded too.
        self.state.abandon();
        self.process.shared.unregister(&self.id);
        self.process
            .shared
            .call_detached(names::SESSION_CLOSE, &self.session_params());
    }
}
