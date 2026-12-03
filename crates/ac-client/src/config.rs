//! Client configuration and reconnect backoff.

use std::time::Duration;

use ac_protocol::PROTOCOL_VERSION;
use ac_protocol::methods::ClientCapabilities;
use ac_protocol::model::ClientInfo;

/// How a [`crate::Client`] connects and behaves.
///
/// Its `Debug` output hides the token and the pairing code.
#[derive(Clone)]
pub struct ClientConfig {
    /// Who the client is; sent in `initialize` and used as the token name
    /// when redeeming a pairing code.
    pub client: ClientInfo,
    /// The access token (`act_...`). Absent on a Unix socket and over SSH.
    pub token: Option<String>,
    /// A one-time pairing code. Used only when `token` is absent: the client
    /// calls `auth/pair/redeem` before `initialize` and keeps the token it
    /// gets for later reconnects (see [`crate::Handshake::paired`]).
    pub pairing_code: Option<String>,
    /// Capabilities advertised in `initialize` (reserved in version 1).
    pub capabilities: ClientCapabilities,
    /// The highest protocol version to offer. Defaults to
    /// [`PROTOCOL_VERSION`].
    pub protocol: u32,
    /// Default timeout of a call, from the moment it is made (time spent
    /// waiting for a reconnect counts).
    pub call_timeout: Duration,
    /// How long opening a transport may take.
    pub connect_timeout: Duration,
    /// How long the handshake (`auth/pair/redeem` and `initialize`) may take.
    pub handshake_timeout: Duration,
    /// Delays between reconnect attempts.
    pub backoff: Backoff,
    /// When set, the client sends `ping` at this interval while connected
    /// and treats a ping unanswered after another interval as a lost
    /// connection. Off by default.
    pub keepalive: Option<Duration>,
    /// How long sending one message may take. A transport whose peer stops
    /// reading blocks sends; past this the connection counts as lost and
    /// the client reconnects.
    pub send_timeout: Duration,
    /// How long a connection must stay up before the reconnect backoff
    /// starts again from its first delay. A connection that drops sooner
    /// counts as a failed attempt, so a server that accepts and then drops
    /// at once is retried with growing delays and
    /// [`Backoff::max_attempts`] still applies.
    pub stable_after: Duration,
    /// How many updates each [`crate::SessionSubscription`],
    /// [`crate::ServerFeed`] and [`crate::Notifications`] buffers for a
    /// consumer that has not read them yet (at least 4). What happens when
    /// one fills is documented on each type.
    pub event_buffer: usize,
}

/// What `Debug` shows in place of a secret.
const REDACTED: &str = "<redacted>";

impl std::fmt::Debug for ClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientConfig")
            .field("client", &self.client)
            .field("token", &self.token.as_ref().map(|_| REDACTED))
            .field(
                "pairing_code",
                &self.pairing_code.as_ref().map(|_| REDACTED),
            )
            .field("capabilities", &self.capabilities)
            .field("protocol", &self.protocol)
            .field("call_timeout", &self.call_timeout)
            .field("connect_timeout", &self.connect_timeout)
            .field("handshake_timeout", &self.handshake_timeout)
            .field("backoff", &self.backoff)
            .field("keepalive", &self.keepalive)
            .field("send_timeout", &self.send_timeout)
            .field("stable_after", &self.stable_after)
            .field("event_buffer", &self.event_buffer)
            .finish()
    }
}

impl ClientConfig {
    /// A configuration with defaults: 30 s call timeout, 10 s connect,
    /// handshake and send timeouts, the default backoff, no keepalive, a
    /// connection stable after 10 s, and buffers of 1024 updates.
    pub fn new(client: ClientInfo) -> Self {
        Self {
            client,
            token: None,
            pairing_code: None,
            capabilities: ClientCapabilities::default(),
            protocol: PROTOCOL_VERSION,
            call_timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            handshake_timeout: Duration::from_secs(10),
            backoff: Backoff::default(),
            keepalive: None,
            send_timeout: Duration::from_secs(10),
            stable_after: Duration::from_secs(10),
            event_buffer: 1024,
        }
    }

    /// Sets the access token.
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Sets a pairing code to redeem when there is no token.
    pub fn with_pairing_code(mut self, code: impl Into<String>) -> Self {
        self.pairing_code = Some(code.into());
        self
    }
}

/// Exponential backoff between reconnect attempts.
#[derive(Debug, Clone, PartialEq)]
pub struct Backoff {
    /// The delay before the first retry.
    pub initial: Duration,
    /// The longest delay.
    pub max: Duration,
    /// Each delay is the previous one times this.
    pub multiplier: f64,
    /// When true, each delay is a random value between half of it and all
    /// of it, so many clients do not reconnect in lockstep.
    pub jitter: bool,
    /// Give up after this many consecutive failed attempts. `None` retries
    /// forever.
    pub max_attempts: Option<u32>,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            initial: Duration::from_millis(250),
            max: Duration::from_secs(30),
            multiplier: 2.0,
            jitter: true,
            max_attempts: None,
        }
    }
}

impl Backoff {
    /// The delay before retry number `attempt` (1 for the first retry).
    pub fn delay(&self, attempt: u32) -> Duration {
        let exp = attempt.saturating_sub(1).min(64);
        let factor = self
            .multiplier
            .max(1.0)
            .powi(i32::try_from(exp).unwrap_or(64));
        let max = self.max.as_secs_f64();
        let secs = (self.initial.as_secs_f64() * factor).min(max);
        let secs = if self.jitter && secs > 0.0 {
            rand::random_range(secs / 2.0..=secs)
        } else {
            secs
        };
        Duration::try_from_secs_f64(secs).unwrap_or(self.max)
    }

    /// True when another attempt is allowed after `failures` consecutive
    /// failures.
    pub fn allows(&self, failures: u32) -> bool {
        self.max_attempts.is_none_or(|max| failures < max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_grow_and_cap() {
        let b = Backoff {
            jitter: false,
            ..Backoff::default()
        };
        assert_eq!(b.delay(1), Duration::from_millis(250));
        assert_eq!(b.delay(2), Duration::from_millis(500));
        assert_eq!(b.delay(3), Duration::from_secs(1));
        assert_eq!(b.delay(40), Duration::from_secs(30));
    }

    #[test]
    fn jitter_stays_in_range() {
        let b = Backoff::default();
        for attempt in 1..10 {
            let d = b.delay(attempt);
            let full = Backoff {
                jitter: false,
                ..b.clone()
            }
            .delay(attempt);
            assert!(d <= full && d >= full / 2);
        }
    }

    #[test]
    fn max_attempts() {
        let b = Backoff {
            max_attempts: Some(2),
            ..Backoff::default()
        };
        assert!(b.allows(1));
        assert!(!b.allows(2));
        assert!(Backoff::default().allows(u32::MAX));
    }
}
