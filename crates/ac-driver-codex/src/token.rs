//! Resume tokens: JSON naming the Codex thread, `{"codex_thread": "<id>"}`.
//! Both `ready` and `fork` issue them; `open` with one resumes the thread
//! with `thread/resume`.

use ac_protocol::driver::{DriverError, ResumeToken};
use serde::{Deserialize, Serialize};

/// What a resume token holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionToken {
    /// The Codex thread id.
    pub codex_thread: String,
}

impl SessionToken {
    /// A token for a thread.
    pub fn new(thread_id: &str) -> Self {
        Self {
            codex_thread: thread_id.to_owned(),
        }
    }

    /// The opaque token.
    pub fn encode(&self) -> ResumeToken {
        ResumeToken(
            serde_json::to_string(self)
                .unwrap_or_else(|_| format!("{{\"codex_thread\":\"{}\"}}", self.codex_thread)),
        )
    }

    /// Reads a token this driver issued.
    pub fn decode(t: &ResumeToken) -> Result<Self, DriverError> {
        serde_json::from_str::<Self>(&t.0)
            .ok()
            .filter(|s| !s.codex_thread.is_empty())
            .ok_or_else(|| DriverError::InvalidParams {
                message: "not a resume token from the Codex driver".into(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let t = SessionToken::new("019a-thread").encode();
        assert_eq!(
            SessionToken::decode(&t).unwrap().codex_thread,
            "019a-thread"
        );
        assert!(SessionToken::decode(&ResumeToken("x".into())).is_err());
    }
}
