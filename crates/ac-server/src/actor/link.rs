//! [`DriverLink`]: an open driver session and its event stream.
//!
//! The driver's bounded event channel is drained by a forwarding task into
//! an unbounded queue the actor reads, so the driver can always send (even
//! from inside a method the actor is awaiting), as the driver contract
//! requires.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use ac_driver_api::DriverSession;
use ac_driver_api::protocol::{DriverError, DriverEvent, OpenParams, ReadyEvent, ResumeToken};
use ac_protocol::driver::McpServer;
use ac_protocol::model::{Capabilities, SessionConfig};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::config::rules::{PROJECT_RULES_SETTING, USER_RULES_SETTING, rules_json};
use crate::server::Shared;
use crate::server::agents::AgentEntry;
use crate::services::WorkspaceCtx;

/// An open driver session.
pub(crate) struct DriverLink {
    pub session: Box<dyn DriverSession>,
    /// `project_trusted` as this driver session was opened with: the
    /// harness may have loaded the project's own files (see
    /// [`super::trust`]).
    pub project_trusted: bool,
    events: mpsc::UnboundedReceiver<DriverEvent>,
    pending: VecDeque<DriverEvent>,
    forwarder: AbortOnDrop,
}

/// Stops the forwarding task when the link goes away.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl DriverLink {
    /// The next event, or `None` when the driver dropped its sender.
    pub(crate) async fn next_event(&mut self) -> Option<DriverEvent> {
        if let Some(e) = self.pending.pop_front() {
            return Some(e);
        }
        self.events.recv().await
    }

    /// Closes the driver session (with a timeout) and drops it.
    pub(crate) async fn close(self, timeout: Duration) {
        let DriverLink {
            session,
            forwarder,
            events,
            pending,
            ..
        } = self;
        if let Ok(Err(e)) = tokio::time::timeout(timeout, session.close()).await {
            tracing::warn!(error = %e, "closing a driver session failed");
        }
        drop((forwarder, events, pending));
    }

    /// Closes the driver session (with a timeout) and returns the events it
    /// had already sent, in order: those queued, then those still in flight
    /// until the driver drops its channel, waiting at most `grace` for that.
    pub(crate) async fn close_draining(
        self,
        timeout: Duration,
        grace: Duration,
    ) -> Vec<DriverEvent> {
        let DriverLink {
            session,
            forwarder,
            mut events,
            pending,
            ..
        } = self;
        if let Ok(Err(e)) = tokio::time::timeout(timeout, session.close()).await {
            tracing::warn!(error = %e, "closing a driver session failed");
        }
        let mut out: Vec<DriverEvent> = pending.into();
        let deadline = tokio::time::Instant::now() + grace;
        while let Ok(Some(e)) = tokio::time::timeout_at(deadline, events.recv()).await {
            out.push(e);
        }
        drop(forwarder);
        out
    }
}

/// How long [`DriverLink::close_draining`] waits for events still in flight
/// after a failed interrupt.
pub(crate) const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// What [`open`] produced.
pub(crate) struct Opened {
    pub link: DriverLink,
    pub ready: ReadyEvent,
    pub capabilities: Capabilities,
}

/// Runs a driver call with the server's timeout. A timeout is reported as
/// `crashed`: the call's future was dropped, so the session is broken.
pub(crate) async fn timed<T>(
    timeout: Duration,
    fut: impl Future<Output = Result<T, DriverError>>,
) -> Result<T, DriverError> {
    match tokio::time::timeout(timeout, fut).await {
        Ok(r) => r,
        Err(_) => Err(DriverError::Crashed {
            message: format!("the driver did not answer within {}s", timeout.as_secs()),
        }),
    }
}

/// Opens (or resumes) a driver session for an agent in a workspace.
/// `title` is the session's title when a person gave it (see
/// `OpenParams::title`); `None` while it has none or only a provisional one.
pub(crate) async fn open(
    shared: &Arc<Shared>,
    agent: &AgentEntry,
    ctx: &WorkspaceCtx,
    config: SessionConfig,
    resume: Option<ResumeToken>,
    title: Option<String>,
) -> Result<Opened, DriverError> {
    // The server's own settings (`auto_push`) never reach a driver; the
    // callers put them back on what the driver reports.
    let config = super::push::for_driver(config);
    let questions = crate::questions::is_questions(&ctx.project.id);
    // Check the actual driver at the last boundary too, including forks
    // and sessions restored from before the policy was installed.
    let restricted = shared.projects.restricted.get(&ctx.project.id);
    if let Some(policy) = restricted
        && !policy
            .driver(&agent.def)
            .is_some_and(|d| Arc::ptr_eq(&d, &agent.driver))
    {
        return Err(DriverError::InvalidParams {
            message: "this agent cannot run under the project's nono policy".into(),
        });
    }
    // MCP configuration travels over the driver protocol. Refuse these
    // direct credential channels before any driver can receive them.
    if restricted.is_some()
        && agent.def.mcp_servers.iter().any(|mcp| match mcp {
            McpServer::Stdio(s) => !s.env.is_empty(),
            McpServer::Http(s) => !s.headers.is_empty(),
            McpServer::Sse(s) => !s.headers.is_empty(),
            McpServer::Unknown(_) => true,
        })
    {
        return Err(DriverError::InvalidParams {
            message:
                "nono sessions require MCP servers without inline environment variables or headers"
                    .into(),
        });
    }
    let limits = &shared.config.limits;
    let (tx, mut rx) = mpsc::channel(limits.driver_event_buffer.max(1));
    let (utx, urx) = mpsc::unbounded_channel();
    let forwarder = tokio::spawn(async move {
        while let Some(e) = rx.recv().await {
            if utx.send(e).is_err() {
                break;
            }
        }
    });
    // The project's trust as stored now (the caller's copy may be older),
    // once start-up repair has settled it: a driver must not load the
    // project's own harness files unless a person trusts the project.
    let project = if questions {
        None
    } else {
        crate::server::session_agent::settled_project(shared, &ctx.project.id)
            .await
            .ok()
            .flatten()
    };
    let project_trusted = project.as_ref().is_some_and(|p| p.trusted);
    let mut agent_settings = agent.def.settings.clone();
    // A repository may never choose which session's temporary grants to use.
    let key = crate::config::nono::access::SESSION;
    agent_settings.remove(key);
    if !questions
        && shared
            .projects
            .access(&agent.def.driver, &ctx.project.id)
            .is_some()
        && let Some(sid) = &ctx.session_id
    {
        agent_settings.insert(key.into(), serde_json::json!(sid));
    }
    if !questions && shared.projects.enforces_rules(&agent.def.driver) {
        // Always set, so an agent file cannot set these layers itself.
        // The project could not be read: the user's rules still apply.
        let (user, own) = match &project {
            Some(p) => shared.projects.rule_layers(p).await,
            None => (shared.projects.user_rules().to_vec(), Vec::new()),
        };
        agent_settings.insert(USER_RULES_SETTING.into(), rules_json(&user));
        agent_settings.insert(PROJECT_RULES_SETTING.into(), rules_json(&own));
    }
    let mut params = OpenParams {
        agent_id: agent.def.id.clone(),
        agent_settings,
        cwd: ctx.path.clone(),
        resume,
        config: config.clone(),
        system_prompt: agent.def.system_prompt.clone(),
        mcp_servers: agent.def.mcp_servers.clone(),
        project_trusted,
        // A person's title (not a provisional one): the driver then does
        // not name the session itself.
        title,
    };
    let host: Arc<dyn ac_driver_api::host::DriverHost> = if questions {
        crate::questions::prepare(shared, agent, &mut params).await?;
        Arc::new(ac_driver_api::host::NullHost)
    } else if restricted.is_some() {
        // No file or terminal RPCs through the unsandboxed daemon.
        Arc::new(ac_driver_api::host::NullHost)
    } else {
        shared.services.workspace.driver_host(ctx)
    };
    let opened = timed(
        limits.driver_call_timeout,
        agent.driver.open(params, host, tx),
    )
    .await;
    let forwarder = AbortOnDrop(forwarder);
    let session = opened?;
    let mut link = DriverLink {
        session,
        project_trusted,
        events: urx,
        pending: VecDeque::new(),
        forwarder,
    };
    let capabilities = link.session.capabilities();
    // `ready` was sent before `open` returned; it is the first event.
    let first = tokio::time::timeout(limits.driver_call_timeout, link.events.recv()).await;
    // Older bridges fall back to their normal mode for unknown modes.
    // Require an explicit acknowledgement before sending any user input.
    if questions
        && !matches!(&first, Ok(Some(DriverEvent::Ready(r))) if crate::questions::acknowledged(r, &capabilities))
    {
        link.close(limits.driver_call_timeout).await;
        return Err(DriverError::Unsupported {
            capability: "questions".into(),
        });
    }
    let ready = match first {
        Ok(Some(DriverEvent::Ready(r))) => r,
        Ok(Some(other)) => {
            tracing::warn!("driver sent an event before `ready`");
            link.pending.push_back(other);
            ReadyEvent {
                resume_token: None,
                config,
                capabilities: None,
            }
        }
        _ => ReadyEvent {
            resume_token: None,
            config,
            capabilities: None,
        },
    };
    let capabilities = ready.capabilities.clone().unwrap_or(capabilities);
    Ok(Opened {
        link,
        ready,
        capabilities,
    })
}
