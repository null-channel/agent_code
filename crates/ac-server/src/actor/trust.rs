//! A project's trust, checked before a new turn or a fork.
//!
//! The open driver session keeps the agent definition it was opened with.
//! When trust in the session's project has been withdrawn since:
//!
//! - a session created on one of the project's own agents (bound) is
//!   refused, saying why; a turn already running was let finish;
//! - a session on a server agent that ran with something from the project
//!   (its MCP servers, a driver made for it) reopens its driver session on
//!   the server's agent when the driver can resume; one that cannot resume
//!   keeps its driver session, so the conversation is not lost, until it
//!   closes.

use ac_protocol::ErrorObject;

use super::Actor;
use crate::server::session_agent::{current_project, not_trusted_for_session};

impl Actor {
    /// Checks the project's trust (see the module documentation). Returns
    /// whether the session is bound to its project.
    pub(super) async fn check_trust(&mut self) -> Result<bool, ErrorObject> {
        let bound = self
            .shared
            .bindings
            .is_bound(&self.shared.db, &self.sid)
            .await?;
        let scoped = self.agent.as_ref().is_some_and(|a| a.scope.is_some());
        if !bound && !scoped {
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
        if self.driver.is_some() && self.session.capabilities.resume && self.turn.is_none() {
            tracing::info!(
                session = %self.sid,
                "the project is no longer trusted; reopening on the server's agent"
            );
            self.reopen_driver().await?;
        }
        Ok(false)
    }
}
