//! Which WebSocket servers the page may reach, and how far.
//!
//! The page has no network access of its own: the content security policy
//! allows connections only to the shell (`connect-src ipc:`), so every
//! WebSocket server is reached through [`crate::target`]. A server in the
//! saved list (`servers.json`) gets an ordinary link. Any other address gets
//! a *check* link only, which is what the server dialog needs to test an
//! address before it is saved: it carries at most [`CHECK_MESSAGES`] messages
//! from the page, only the handshake's methods ([`CHECK_METHODS`]), at most
//! [`CHECK_BYTES`] in all, and is closed after [`CHECK_LIFETIME`]. A
//! connection to a server not in the list therefore cannot carry a session,
//! a prompt or a file; only what the handshake holds (the token being tried,
//! the client's name).
//!
//! What this does not stop: anything running in the page can call
//! `servers_save` to add an address, then reach it with an ordinary link.
//! The list is shown on the Servers page, and a change to it is a write to
//! `servers.json` the person can see, but the shell does not ask the person
//! itself. See the README, "Network access".

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::bridge::LinkId;

/// The methods a check link carries: redeeming a pairing code, then
/// `initialize`.
pub const CHECK_METHODS: &[&str] = &["auth/pair/redeem", "initialize"];
/// The most messages a check link carries from the page.
pub const CHECK_MESSAGES: usize = 4;
/// The most bytes a check link carries from the page, all messages together.
pub const CHECK_BYTES: usize = 16 * 1024;
/// How long a check link lives (the web app's check gives up after 16 s).
pub const CHECK_LIFETIME: Duration = Duration::from_secs(30);

/// Why a message was not sent on a check link.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckError {
    #[error("{0} is not sent to a server that is not in the list")]
    Method(String),
    #[error("only the handshake is sent to a server that is not in the list")]
    NotARequest,
    #[error("too much was sent to a server that is not in the list")]
    Budget,
}

#[derive(Debug, Default, Clone, Copy)]
struct Spent {
    messages: usize,
    bytes: usize,
}

/// The check links that are open, with what each has carried.
#[derive(Debug, Default)]
pub struct CheckLinks {
    open: Mutex<HashMap<LinkId, Spent>>,
}

impl CheckLinks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks `id` as a check link.
    pub fn add(&self, id: LinkId) {
        self.lock().insert(id, Spent::default());
    }

    /// Forgets `id` (closed, or its time is up).
    pub fn remove(&self, id: LinkId) {
        self.lock().remove(&id);
    }

    pub fn is_check(&self, id: LinkId) -> bool {
        self.lock().contains_key(&id)
    }

    /// Whether `messages` may go out on link `id`; counts them when they
    /// may. Any link that is not a check link may carry anything.
    pub fn allow(&self, id: LinkId, messages: &[String]) -> Result<(), CheckError> {
        let mut open = self.lock();
        let Some(spent) = open.get_mut(&id) else {
            return Ok(());
        };
        let mut next = *spent;
        for text in messages {
            next.messages += 1;
            next.bytes += text.len();
            if next.messages > CHECK_MESSAGES || next.bytes > CHECK_BYTES {
                return Err(CheckError::Budget);
            }
            let value: serde_json::Value =
                serde_json::from_str(text).map_err(|_| CheckError::NotARequest)?;
            let method = value
                .get("method")
                .and_then(serde_json::Value::as_str)
                .ok_or(CheckError::NotARequest)?;
            if !CHECK_METHODS.contains(&method) {
                return Err(CheckError::Method(method.to_owned()));
            }
        }
        *spent = next;
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<LinkId, Spent>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str) -> String {
        serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": {} }).to_string()
    }

    #[test]
    fn an_ordinary_link_carries_anything() {
        let checks = CheckLinks::new();
        let many: Vec<String> = (0..50).map(|_| request("session/list")).collect();
        assert_eq!(checks.allow(7, &many), Ok(()));
    }

    #[test]
    fn a_check_link_carries_only_the_handshake() {
        let checks = CheckLinks::new();
        checks.add(1);
        assert!(checks.is_check(1));
        assert_eq!(
            checks.allow(1, &[request("auth/pair/redeem"), request("initialize")]),
            Ok(())
        );
        assert_eq!(
            checks.allow(1, &[request("session/list")]),
            Err(CheckError::Method("session/list".into()))
        );
        assert_eq!(
            checks.allow(1, &[r#"{"jsonrpc":"2.0","id":1,"result":{}}"#.into()]),
            Err(CheckError::NotARequest)
        );
        checks.remove(1);
        assert!(!checks.is_check(1));
    }

    #[test]
    fn a_check_link_has_a_budget() {
        let checks = CheckLinks::new();
        checks.add(2);
        for _ in 0..CHECK_MESSAGES {
            assert_eq!(checks.allow(2, &[request("initialize")]), Ok(()));
        }
        assert_eq!(
            checks.allow(2, &[request("initialize")]),
            Err(CheckError::Budget)
        );
        checks.add(3);
        let big = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "client": { "name": "x".repeat(CHECK_BYTES) } },
        })
        .to_string();
        assert_eq!(checks.allow(3, &[big]), Err(CheckError::Budget));
        // A refused batch counts nothing: the link can still send its handshake.
        assert_eq!(checks.allow(3, &[request("initialize")]), Ok(()));
    }
}
