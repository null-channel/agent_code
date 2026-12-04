//! `session_title` rules: a title is not empty, a session is named at most
//! once, and the usage a title carries follows the usage rules that do not
//! depend on turns.

use ac_protocol::driver::SessionTitleEvent;
use ac_protocol::model::Capabilities;

use super::rules::Rule;
use super::usage::usage_shape;

/// Tracks whether a session has been named.
#[derive(Debug, Default)]
pub(super) struct TitleCheck {
    sent: bool,
}

impl TitleCheck {
    /// Checks one `session_title` event.
    pub(super) fn check(
        &mut self,
        e: &SessionTitleEvent,
        caps: Option<&Capabilities>,
    ) -> Vec<(Rule, String)> {
        let mut out = Vec::new();
        if self.sent {
            out.push((
                Rule::SessionTitle,
                "`session_title` sent more than once".to_owned(),
            ));
        }
        self.sent = true;
        if e.title.trim().is_empty() {
            out.push((
                Rule::SessionTitle,
                "`session_title` with an empty title".to_owned(),
            ));
        }
        if let Some(u) = &e.usage {
            // A title is usually made by another model than the session's,
            // and the server prices its row by that model: one `models`
            // entry naming it is allowed whatever the `usage` capability.
            out.extend(usage_shape(u, caps, "session_title.usage", true));
        }
        out
    }
}
