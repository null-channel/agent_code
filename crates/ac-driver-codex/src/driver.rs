//! [`CodexDriver`]: the [`Driver`] for Codex.

use std::sync::{Arc, Mutex as StdMutex};

use ac_driver_api::{Driver, DriverHost, DriverSession, EventEmitter, EventSender};
use ac_protocol::DriverKind;
use ac_protocol::driver::{
    DriverDescriptor, DriverError, DriverProbeParams, OpenParams, ProbeReport, ReadyEvent,
};
use ac_protocol::model::{PermissionMode, SessionConfig};
use async_trait::async_trait;
use tokio::sync::Mutex;

use crate::config::{Settings, mode_from_codex, policy_for};
use crate::probe::{self, LOGIN_HINT};
use crate::session::state::capabilities;
use crate::session::{CodexSession, Shared, State};
use crate::title::{Running, TitlePrices, Titling};
use crate::token::SessionToken;
use crate::transport::{Launcher, ProcessLauncher};
use crate::usage::UsageTracker;
use crate::wire::client::{ThreadOpenResponse, ThreadResumeParams, ThreadStartParams};

/// The driver kind, as written in config (`driver = "codex"`).
pub const CODEX_KIND: &str = "codex";

/// Runs Codex through `codex app-server`, one app-server per session.
#[derive(Clone)]
pub struct CodexDriver {
    launcher: Arc<dyn Launcher>,
    title_prices: Option<TitlePrices>,
    title_requests: Running,
}

impl std::fmt::Debug for CodexDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexDriver").finish_non_exhaustive()
    }
}

impl Default for CodexDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexDriver {
    /// The driver, spawning the real `codex` binary.
    pub fn new() -> Self {
        Self::with_launcher(Arc::new(ProcessLauncher))
    }

    /// The driver with another way to start the app-server (tests use a
    /// scripted fake).
    pub fn with_launcher(launcher: Arc<dyn Launcher>) -> Self {
        Self {
            launcher,
            title_prices: None,
            title_requests: Running::default(),
        }
    }

    /// How many title requests of this driver's sessions are running. For
    /// tests: closing a session leaves none of its own.
    #[doc(hidden)]
    pub fn running_title_requests(&self) -> usize {
        self.title_requests.get()
    }

    /// Prices for choosing the cheapest model for title requests. Without
    /// them, a title is made by the session's own model.
    pub fn with_title_prices(mut self, prices: TitlePrices) -> Self {
        self.title_prices = Some(prices);
        self
    }
}

#[async_trait]
impl Driver for CodexDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            kind: DriverKind::from(CODEX_KIND),
            name: "Codex".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        let settings = Settings::from_map(&params.agent_settings);
        probe::probe(self.launcher.as_ref(), &settings, params.cwd.clone()).await
    }

    async fn open(
        &self,
        params: OpenParams,
        _host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        let settings = Settings::from_map(&params.agent_settings);
        let resume = params
            .resume
            .as_ref()
            .map(SessionToken::decode)
            .transpose()?;
        let conn = probe::connect(
            self.launcher.as_ref(),
            &settings,
            Some(params.cwd.clone()),
            settings.request_timeout,
        )
        .await?;
        let account = probe::read_account(&conn.rpc).await;
        if let Some(a) = &account
            && !probe::is_authenticated(a)
        {
            return Err(DriverError::NotAuthenticated {
                message: LOGIN_HINT.into(),
            });
        }
        let billing = account.as_ref().and_then(probe::billing_for);
        let models = probe::list_models(&conn.rpc).await;

        // A requested mode Codex does not enforce falls back to `ask`.
        let requested = params.config.permission_mode.clone().map(|m| {
            if policy_for(&m).is_some() {
                m
            } else {
                PermissionMode::Ask
            }
        });
        let policy = requested.as_ref().and_then(policy_for);
        let mcp = probe::mcp_config(&params.mcp_servers);
        let instructions = params.system_prompt.clone().filter(|s| !s.is_empty());
        let (method, opened) = match &resume {
            None => {
                let p = ThreadStartParams {
                    cwd: params.cwd.clone(),
                    model: params.config.model.clone(),
                    approval_policy: policy.map(|p| p.approval.to_owned()),
                    sandbox: policy.map(|p| p.sandbox_mode.to_owned()),
                    developer_instructions: instructions,
                    config: mcp,
                    ephemeral: None,
                };
                (
                    "thread/start",
                    conn.rpc
                        .call::<_, ThreadOpenResponse>("thread/start", &p)
                        .await,
                )
            }
            Some(token) => {
                let p = ThreadResumeParams {
                    thread_id: token.codex_thread.clone(),
                    cwd: params.cwd.clone(),
                    model: params.config.model.clone(),
                    approval_policy: policy.map(|p| p.approval.to_owned()),
                    sandbox: policy.map(|p| p.sandbox_mode.to_owned()),
                    developer_instructions: instructions,
                    config: mcp,
                };
                ("thread/resume", conn.rpc.call("thread/resume", &p).await)
            }
        };
        let opened = opened.map_err(|e| DriverError::Agent {
            message: format!("`{method}` failed: {e}"),
        })?;
        if opened.thread.id.is_empty() {
            return Err(DriverError::Agent {
                message: format!("`{method}` returned no thread id"),
            });
        }

        let config = SessionConfig {
            model: opened.model.clone().or(params.config.model.clone()),
            effort: params
                .config
                .effort
                .clone()
                .or(opened.reasoning_effort.clone()),
            permission_mode: requested.or_else(|| {
                mode_from_codex(opened.approval_policy.as_ref(), opened.sandbox.as_ref())
            }),
            options: Default::default(),
            // The server's own setting; it keeps the value itself.
            auto_push: None,
        };
        let mut usage = if resume.is_some() {
            UsageTracker::resumed()
        } else {
            UsageTracker::fresh()
        };
        usage.set_billing(billing.clone());
        let mut state = State::new(config.clone(), models, usage);
        state.billing = billing;
        // Named by the driver only when new and opened without a title.
        let given = params
            .title
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty());
        state.titling = Titling::new(
            resume.is_none() && !given,
            &settings,
            params.cwd.clone(),
            self.title_prices.clone(),
            self.title_requests.clone(),
        );
        let caps = capabilities(&state.models, config.model.as_deref());
        state.caps = caps.clone();

        let emitter = EventEmitter::new(events);
        let shared = Arc::new(Shared {
            rpc: conn.rpc,
            emitter: emitter.clone(),
            thread_id: opened.thread.id.clone(),
            state: Mutex::new(state),
            guard: StdMutex::new(Some(conn.guard)),
            caps: StdMutex::new(caps),
            title: StdMutex::default(),
        });
        let ready = ReadyEvent {
            resume_token: Some(SessionToken::new(&opened.thread.id).encode()),
            config,
            capabilities: None,
        };
        emitter.ready(ready).await.map_err(|e| DriverError::Other {
            code: "internal".into(),
            message: format!("could not send `ready`: {e}"),
        })?;
        Ok(Box::new(CodexSession::start(shared, conn.inbound)))
    }
}
