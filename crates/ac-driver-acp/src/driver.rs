//! [`AcpDriver`]: probe and open.

use std::sync::Arc;
use std::time::Duration;

use ac_driver_api::{Driver, DriverHost, DriverSession, EventEmitter, EventSender};
use ac_protocol::driver::{
    DriverDescriptor, DriverError, DriverProbeParams, OpenParams, ProbeReport, ReadyEvent,
    ResumeToken,
};
use ac_protocol::ids::DriverKind;
use ac_protocol::model::{Capabilities, CostDetail, Reasoning, Rewind, SystemPrompt, UsageDetail};
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema as acp;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::connect::{AgentConnector, Launch, ProcessConnector};
use crate::rpc::{self, Connection, RpcError};
use crate::session::{AcpSession, apply_plan, rpc_error};
use crate::settings::AcpSettings;
use crate::shown;
use crate::state::{Inner, Phase};
use crate::usage::declares_per_turn;
use crate::{KIND, pump};

/// The driver for any agent speaking ACP v1 over stdio. Kind `acp`.
#[derive(Clone)]
pub struct AcpDriver {
    connector: Arc<dyn AgentConnector>,
    host_services: bool,
}

impl std::fmt::Debug for AcpDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpDriver").finish_non_exhaustive()
    }
}

impl Default for AcpDriver {
    fn default() -> Self {
        Self::new()
    }
}

/// What a resume token holds.
#[derive(Debug, Serialize, Deserialize)]
struct Token {
    session_id: String,
}

impl AcpDriver {
    /// A driver that spawns each agent's `command`.
    pub fn new() -> Self {
        Self::with_connector(Arc::new(ProcessConnector))
    }

    /// A driver that starts agents with `connector` (for tests and
    /// embeddings that reach the agent another way).
    pub fn with_connector(connector: Arc<dyn AgentConnector>) -> Self {
        Self {
            connector,
            host_services: true,
        }
    }

    /// Do not advertise file or terminal services to a sandboxed agent.
    pub fn without_host_services(mut self) -> Self {
        self.host_services = false;
        self
    }
}

/// What we offer the agent at `initialize`.
pub(crate) fn initialize_request(host_services: bool) -> acp::InitializeRequest {
    let caps = acp::ClientCapabilities::new()
        .fs(acp::FileSystemCapabilities::new()
            .read_text_file(host_services)
            .write_text_file(host_services))
        .terminal(host_services)
        .session(
            acp::ClientSessionCapabilities::new().config_options(
                acp::SessionConfigOptionsCapabilities::new()
                    .boolean(acp::BooleanConfigOptionCapabilities::new()),
            ),
        )
        .elicitation(
            acp::ElicitationCapabilities::new().form(acp::ElicitationFormCapabilities::new()),
        );
    acp::InitializeRequest::new(ProtocolVersion::V1)
        .client_capabilities(caps)
        .client_info(acp::Implementation::new(
            "agentcode",
            env!("CARGO_PKG_VERSION"),
        ))
}

async fn initialize(
    conn: &Connection,
    host_services: bool,
    timeout: Duration,
) -> Result<acp::InitializeResponse, RpcError> {
    conn.request_typed(
        "initialize",
        &initialize_request(host_services),
        Some(timeout),
    )
    .await
}

fn supports_override(init: &acp::InitializeResponse) -> bool {
    init.agent_capabilities
        .session_capabilities
        .system_prompt
        .as_ref()
        .and_then(|s| s.mode.as_ref())
        .is_some_and(|m| m.override_.is_some())
}

/// The capabilities `initialize` advertises (config and commands come
/// later, from the session).
pub(crate) fn init_caps(init: &acp::InitializeResponse, settings: &AcpSettings) -> Capabilities {
    let a = &init.agent_capabilities;
    let s = &a.session_capabilities;
    Capabilities {
        resume: a.load_session || s.resume.is_some(),
        steer: false,
        fork: false,
        rewind: Rewind::None,
        images: a.prompt_capabilities.image,
        reasoning: Reasoning::None,
        plan: false,
        // We advertise form elicitation, which becomes question requests.
        questions: true,
        subagents: false,
        usage: if declares_per_turn(init) {
            UsageDetail::PerTurn
        } else {
            UsageDetail::ContextOnly
        },
        cost: CostDetail::Cumulative,
        rate_limits: false,
        mcp_passthrough: true,
        system_prompt: match (
            &s.system_prompt,
            settings.replace_system_prompt && supports_override(init),
        ) {
            (None, _) => SystemPrompt::None,
            (Some(_), true) => SystemPrompt::Replace,
            (Some(_), false) => SystemPrompt::Append,
        },
        permission_modes: Vec::new(),
        config: Vec::new(),
        commands: Vec::new(),
    }
}

/// What a session setup response offers.
struct SetupResult {
    session_id: String,
    modes: Option<acp::SessionModeState>,
    config_options: Option<Vec<acp::SessionConfigOption>>,
}

fn is_auth_required(e: &RpcError) -> bool {
    matches!(e, RpcError::Remote(o) if o.code.0 == -32000)
}

async fn authenticate(inner: &Inner, init: &acp::InitializeResponse) -> Result<(), DriverError> {
    let method = match &inner.settings.auth_method {
        Some(m) => init.auth_methods.iter().find(|a| a.id().to_string() == *m),
        None => init
            .auth_methods
            .iter()
            .find(|a| matches!(a, acp::AuthMethod::Agent(_))),
    };
    let Some(method) = method else {
        let mut message = "the agent needs you to sign in".to_owned();
        for m in &init.auth_methods {
            if let acp::AuthMethod::Terminal(t) = m {
                let cmd = inner
                    .settings
                    .command
                    .iter()
                    .chain(t.args.iter())
                    .cloned()
                    .collect::<Vec<_>>();
                // The arguments and the name come from the agent: bounded.
                message.push_str(&format!(
                    "; {}: run `{}` in a terminal (as the agent suggests)",
                    shown::command(&t.name),
                    shown::command(&cmd.join(" "))
                ));
            } else {
                message.push_str(&format!(
                    "; method `{}` ({})",
                    shown::command(&m.id().to_string()),
                    shown::command(m.name())
                ));
            }
        }
        return Err(DriverError::NotAuthenticated { message });
    };
    let req = acp::AuthenticateRequest::new(method.id().clone());
    match inner
        .conn
        .request("authenticate", &req, Some(inner.settings.startup_timeout))
        .await
    {
        Ok(_) => Ok(()),
        Err(RpcError::Remote(e)) => Err(DriverError::NotAuthenticated {
            message: format!("signing in with `{}` failed: {}", method.id(), e.message),
        }),
        Err(e) => Err(rpc_error(inner, e).await),
    }
}

/// `session/new`, `session/resume` or `session/load`.
async fn setup_call(
    inner: &Inner,
    init: &acp::InitializeResponse,
    params: &OpenParams,
) -> Result<SetupResult, RpcError> {
    let a = &init.agent_capabilities;
    let mcp = crate::convert::mcp_servers(&params.mcp_servers, &a.mcp_capabilities);
    let system_prompt = match (&params.system_prompt, &a.session_capabilities.system_prompt) {
        (Some(text), Some(_)) => {
            let mode = if inner.settings.replace_system_prompt && supports_override(init) {
                acp::SystemPromptMode::Override
            } else {
                acp::SystemPromptMode::Append
            };
            Some(
                acp::SystemPrompt::new(vec![acp::ContentBlock::Text(acp::TextContent::new(
                    text.clone(),
                ))])
                .mode(mode),
            )
        }
        _ => None,
    };
    let t = Some(inner.settings.startup_timeout);
    let cwd = params.cwd.clone();
    let Some(token) = &params.resume else {
        let req = acp::NewSessionRequest::new(cwd)
            .mcp_servers(mcp)
            .system_prompt(system_prompt);
        let r: acp::NewSessionResponse = inner.conn.request_typed("session/new", &req, t).await?;
        return Ok(SetupResult {
            session_id: r.session_id.to_string(),
            modes: r.modes,
            config_options: r.config_options,
        });
    };
    let session_id = serde_json::from_str::<Token>(&token.0)
        .map(|t| t.session_id)
        .map_err(|e| RpcError::Encode(format!("not a resume token of this driver: {e}")))?;
    if a.session_capabilities.resume.is_some() {
        let req = acp::ResumeSessionRequest::new(session_id.clone(), cwd)
            .mcp_servers(mcp)
            .system_prompt(system_prompt);
        let r: acp::ResumeSessionResponse =
            inner.conn.request_typed("session/resume", &req, t).await?;
        Ok(SetupResult {
            session_id,
            modes: r.modes,
            config_options: r.config_options,
        })
    } else {
        // The agent replays the conversation as updates before answering;
        // the pump drops them while the session is opening.
        inner.st().session_id = Some(session_id.clone());
        let req = acp::LoadSessionRequest::new(session_id.clone(), cwd)
            .mcp_servers(mcp)
            .system_prompt(system_prompt);
        let r: acp::LoadSessionResponse = inner.conn.request_typed("session/load", &req, t).await?;
        Ok(SetupResult {
            session_id,
            modes: r.modes,
            config_options: r.config_options,
        })
    }
}

/// Everything `open` does before `ready`.
async fn setup(inner: &Inner, params: &OpenParams, host_services: bool) -> Result<(), DriverError> {
    let init = match initialize(&inner.conn, host_services, inner.settings.startup_timeout).await {
        Ok(i) => i,
        Err(e) => return Err(rpc_error(inner, e).await),
    };
    if init.protocol_version != ProtocolVersion::V1 {
        return Err(DriverError::Agent {
            message: format!(
                "the agent speaks ACP version {}; this driver speaks version 1",
                init.protocol_version
            ),
        });
    }
    let mut caps = init_caps(&init, &inner.settings);
    if params.resume.is_some() && !caps.resume {
        return Err(DriverError::Unsupported {
            capability: "resume".into(),
        });
    }
    let result = match setup_call(inner, &init, params).await {
        Err(e) if is_auth_required(&e) => {
            authenticate(inner, &init).await?;
            setup_call(inner, &init, params).await
        }
        other => other,
    };
    let result = match result {
        Ok(r) => r,
        Err(RpcError::Encode(m)) if params.resume.is_some() => {
            return Err(DriverError::InvalidParams { message: m });
        }
        Err(e) => return Err(rpc_error(inner, e).await),
    };
    {
        let mut st = inner.st();
        st.session_id = Some(result.session_id);
        st.can_close = init.agent_capabilities.session_capabilities.close.is_some();
        st.config
            .load(result.config_options.as_deref(), result.modes.as_ref());
        caps.commands = std::mem::take(&mut st.caps.commands);
        st.caps = caps;
        st.refresh_config_caps();
    }
    let plans = inner.st().config.initial_plans(&params.config);
    for plan in plans {
        if let Err(e) = apply_plan(inner, &plan).await {
            tracing::debug!("initial config not applied: {e}");
        }
    }
    inner.st().refresh_config_caps();
    Ok(())
}

#[async_trait]
impl Driver for AcpDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            kind: DriverKind::from(KIND),
            name: "Agent Client Protocol".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        crate::probe::probe(self.connector.as_ref(), params, self.host_services).await
    }

    async fn open(
        &self,
        params: OpenParams,
        host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        let settings = AcpSettings::from_map(&params.agent_settings)?;
        let launch = Launch {
            settings: settings.clone(),
            cwd: params.cwd.clone(),
        };
        let (io, agent) = self.connector.connect(&launch)?;
        let watch_events = events.clone();
        let (conn, rx, io_tasks) = rpc::start(io);
        let inner = Arc::new(Inner::new(
            conn,
            EventEmitter::new(events),
            host,
            settings,
            params.cwd.clone(),
            agent,
            io_tasks,
            params.resume.is_none(),
        ));
        if params.title.is_some() {
            inner.st().may_name = false;
        }
        inner.add_task(tokio::spawn(pump::run(inner.clone(), rx)));
        // The server dropped the event channel: the session is abandoned,
        // even when the agent is idle and sends nothing that would show it.
        let weak = Arc::downgrade(&inner);
        inner.add_task(tokio::spawn(async move {
            watch_events.closed().await;
            drop(watch_events);
            if let Some(inner) = weak.upgrade() {
                tracing::debug!("event channel closed; stopping the agent");
                inner.shutdown();
            }
        }));
        let session = AcpSession { inner };
        let inner = &session.inner;
        // Dropping `session` on error stops the agent and every task.
        setup(inner, &params, self.host_services).await?;
        let mut phase = inner.lifecycle.lock().await;
        if *phase != Phase::Opening {
            return Err(inner
                .crashed("the agent exited while the session was opening")
                .await);
        }
        let ready = {
            let st = inner.st();
            ReadyEvent {
                resume_token: if st.caps.resume {
                    let token = Token {
                        session_id: st.session_id.clone().unwrap_or_default(),
                    };
                    serde_json::to_string(&token).ok().map(ResumeToken)
                } else {
                    None
                },
                config: st.session_config(),
                capabilities: Some(st.caps.clone()),
            }
        };
        if let Err(e) = inner.emitter.ready(ready).await {
            return Err(DriverError::Other {
                code: "internal".into(),
                message: format!("could not send `ready`: {e}"),
            });
        }
        *phase = Phase::Ready;
        drop(phase);
        Ok(Box::new(session))
    }
}
