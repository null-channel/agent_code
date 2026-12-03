//! A project's trust, checked before a new turn or a fork.
//!
//! The open driver session keeps the agent definition it was opened with.
//! When trust in the session's project has been withdrawn since:
//!
//! - a session created on one of the project's own agents (bound) is
//!   refused, saying why; a turn already running was let finish;
//! - a session on a server agent that ran with something from the project
//!   (its MCP servers, a driver made for it) reopens its driver session on
//!   the server's agent before its next turn, resuming the conversation
//!   when the driver can. A driver that cannot resume starts afresh before
//!   a turn (the transcript stays in the store): keeping the open driver
//!   session would keep the project's MCP servers or driver running for
//!   new turns after the person withdrew trust. A fork of such a session
//!   keeps the open driver session (it holds the history being forked) but
//!   opens the new session on the server's agent.
//! - a session on any other agent whose driver session was opened while
//!   the project was trusted (`project_trusted`, so the harness may have
//!   loaded the project's own hooks, settings or MCP servers) is reopened
//!   the same way, so it runs without them from its next turn.

use ac_protocol::ErrorObject;

use super::Actor;
use crate::server::session_agent::{current_project, for_session, not_trusted_for_session};

impl Actor {
    /// Checks the project's trust (see the module documentation). Returns
    /// whether the session is bound to its project. `fresh`: a driver
    /// session that cannot resume is reopened too (before a turn, not a
    /// fork). Afterwards, for an unbound session in an untrusted project,
    /// `self.agent` is the server's agent unless the open driver session
    /// was kept.
    pub(super) async fn check_trust(&mut self, fresh: bool) -> Result<bool, ErrorObject> {
        let bound = self
            .shared
            .bindings
            .is_bound(&self.shared.db, &self.sid)
            .await?;
        let scoped = self.agent.as_ref().is_some_and(|a| a.scope.is_some());
        // A driver session opened while the project was trusted may have
        // loaded the project's own harness files (hooks, MCP servers),
        // whatever agent it runs.
        let opened_trusted = self.driver.as_ref().is_some_and(|l| l.project_trusted);
        if !bound && !scoped && !opened_trusted {
            return Ok(false);
        }
        let project = current_project(&self.shared, &self.project.id).await?;
        self.project.trusted = project.trusted;
        if project.trusted {
            return Ok(bound);
        }
        if bound {
            return Err(not_trusted_for_session(&project, &self.session.agent_id));
        }
        if self.turn.is_some() {
            return Ok(false);
        }
        if self.driver.is_some() && (fresh || self.session.capabilities.resume) {
            tracing::info!(
                session = %self.sid,
                resume = self.session.capabilities.resume,
                "the project is no longer trusted; reopening on the server's agent"
            );
            self.reopen_driver().await?;
        } else if self.driver.is_none() {
            self.agent = Some(for_session(&self.shared, &self.session).await?);
        }
        Ok(false)
    }

    /// Before a call that may make the driver restart its harness with the
    /// parameters it was opened with (a rewind, a configuration change):
    /// a driver session opened while the project was trusted, in a project
    /// no longer trusted, is reopened first with the trust as it is now,
    /// so the harness cannot load the project's own files again. When it
    /// cannot be reopened without losing the conversation (the driver
    /// cannot resume) or a turn is running, the call is refused, saying
    /// why. `what` names the call for that message.
    pub(super) async fn driver_follows_trust(&mut self, what: &str) -> Result<(), ErrorObject> {
        self.check_trust(false).await?;
        let stale = self.driver.as_ref().is_some_and(|l| l.project_trusted)
            && !current_project(&self.shared, &self.project.id)
                .await?
                .trusted;
        if !stale {
            return Ok(());
        }
        if self.turn.is_none() && self.session.capabilities.resume {
            self.reopen_driver().await?;
            return Ok(());
        }
        Err(ErrorObject::invalid_state(format!(
            "cannot {what} now: this session's agent was started while project `{name}` was \
             trusted, the project no longer is, and the agent cannot be restarted without its \
             files while keeping the conversation{running}; start a new turn first (it restarts \
             the agent without them)",
            name = self.project.name,
            running = if self.turn.is_some() {
                " during a turn"
            } else {
                ""
            },
        )))
    }

    /// The agent a fork of this session opens on: the one its driver
    /// session was opened with, except that a session on the server's agent
    /// in a project no longer trusted forks onto the server's agent alone.
    /// Call after [`Self::check_trust`].
    pub(super) async fn agent_for_fork(
        &mut self,
        bound: bool,
    ) -> Result<Option<std::sync::Arc<crate::server::agents::AgentEntry>>, ErrorObject> {
        let scoped = self.agent.as_ref().is_some_and(|a| a.scope.is_some());
        if bound || !scoped || self.project.trusted {
            return Ok(self.agent.clone());
        }
        Ok(Some(for_session(&self.shared, &self.session).await?))
    }
}
