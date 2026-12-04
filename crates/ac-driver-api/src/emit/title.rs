//! [`EventEmitter::session_title`]: naming the session.

use ac_protocol::driver::SessionTitleEvent;
use ac_protocol::model::Usage;

use super::{EmitError, EventEmitter, invalid};

impl EventEmitter {
    /// Sends `session_title`: the agent's name for the session. `usage` is
    /// what making the title cost when the driver made a model call of its
    /// own for it, `None` when it cost nothing extra.
    ///
    /// Refused with [`EmitError::Invalid`] when the title is empty (after
    /// trimming) or the session was already named: a driver names a session
    /// at most once. When to name it (the first turn of a new session, not
    /// a resumed one, not when `OpenParams.title` is present) is the
    /// driver's to decide.
    pub async fn session_title(
        &self,
        title: String,
        usage: Option<Usage>,
    ) -> Result<(), EmitError> {
        let mut s = self.state.lock().await;
        s.check_live()?;
        if title.trim().is_empty() {
            return invalid("`session_title` needs a title that is not empty");
        }
        if s.titled {
            return invalid("the session was already named");
        }
        s.send(SessionTitleEvent { title, usage }.into()).await?;
        s.titled = true;
        Ok(())
    }
}
