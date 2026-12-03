//! Limits on failed pairing redemptions (security review 1, SEC-A-4).
//!
//! A pairing code is 8 characters from 31 (about 40 bits) and lives at most
//! an hour, so guessing is hopeless as long as attempts are few. Attempts
//! are counted per source (an IP address; an IPv6 /64; all loopback
//! addresses together; trusted local peers apart) and overall:
//!
//! - a source with [`Limits::pairing_attempts_source`] failures in the
//!   window is refused until the window moves on;
//! - past [`Limits::pairing_attempts_global`] failures overall, only a
//!   source with no failure in the window may try.
//!
//! So one peer, however many connections it opens, only locks itself out,
//! and a legitimate client from another address still gets its attempt.
//! A brute force gets at most the global count plus one guess per distinct
//! source per window. Attempts are counted when they begin, so concurrent
//! redemptions cannot slip past a limit while their codes are looked up;
//! a successful attempt is given back.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use crate::config::Limits;
use crate::conn::PeerInfo;

/// Sources remembered at once. Past this many with failures in the
/// window, an unknown source is refused like one past the global limit.
const MAX_SOURCES: usize = 4096;

/// Where a pairing attempt comes from.
pub(crate) fn source_of(peer: &PeerInfo) -> String {
    if peer.trusted_local {
        return "local".to_owned();
    }
    let Some(addr) = &peer.remote_addr else {
        return "unknown".to_owned();
    };
    let ip = addr
        .parse::<std::net::SocketAddr>()
        .map(|a| a.ip())
        .or_else(|_| addr.parse::<IpAddr>());
    let Ok(ip) = ip else {
        return "unknown".to_owned();
    };
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 @ IpAddr::V4(_) => v4,
    };
    match ip {
        ip if ip.is_loopback() => "loopback".to_owned(),
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
    }
}

/// Why an attempt was refused without looking at the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// This source failed too often.
    Source,
    /// Too many failures overall, and this source has failed too.
    Global,
}

/// An attempt in progress; give it back with
/// [`PairingLimiter::succeeded`] if it succeeds.
#[derive(Debug)]
pub(crate) struct Attempt {
    source: String,
    at: Instant,
}

#[derive(Default)]
struct SourceState {
    failures: VecDeque<Instant>,
    /// The lockout of this source was logged (once per lockout).
    logged: bool,
}

#[derive(Default)]
struct State {
    all: VecDeque<Instant>,
    sources: HashMap<String, SourceState>,
    logged_global: bool,
}

/// Failed pairing redemptions, per source and overall.
pub(crate) struct PairingLimiter {
    per_source: usize,
    global: usize,
    window: Duration,
    state: Mutex<State>,
}

fn to_usize(n: u32) -> usize {
    usize::try_from(n.max(1)).unwrap_or(usize::MAX)
}

impl PairingLimiter {
    pub(crate) fn new(limits: &Limits) -> Self {
        Self {
            per_source: to_usize(limits.pairing_attempts_source),
            global: to_usize(limits.pairing_attempts_global),
            window: limits.pairing_window,
            state: Mutex::default(),
        }
    }

    fn prune(&self, st: &mut State) {
        let now = Instant::now();
        let old = |t: &Instant| now.duration_since(*t) >= self.window;
        while st.all.front().is_some_and(old) {
            st.all.pop_front();
        }
        st.sources.retain(|_, s| {
            while s.failures.front().is_some_and(old) {
                s.failures.pop_front();
            }
            !s.failures.is_empty()
        });
        if st.all.len() < self.global {
            st.logged_global = false;
        }
    }

    /// Takes one attempt for `source`, or says why it is refused. The check
    /// and the count are one step.
    pub(crate) fn begin(&self, source: &str) -> Result<Attempt, Refused> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        self.prune(&mut st);
        let mine = st.sources.get(source).map_or(0, |s| s.failures.len());
        if mine >= self.per_source {
            if let Some(s) = st.sources.get_mut(source)
                && !s.logged
            {
                s.logged = true;
                tracing::warn!(
                    source,
                    "too many failed pairing attempts from one source; pausing it"
                );
            }
            return Err(Refused::Source);
        }
        let over_global = st.all.len() >= self.global;
        if (over_global && mine > 0) || (mine == 0 && st.sources.len() >= MAX_SOURCES) {
            if !st.logged_global {
                st.logged_global = true;
                tracing::warn!(
                    "too many failed pairing attempts overall; only new sources may try"
                );
            }
            return Err(Refused::Global);
        }
        let at = Instant::now();
        st.all.push_back(at);
        st.sources
            .entry(source.to_owned())
            .or_default()
            .failures
            .push_back(at);
        Ok(Attempt {
            source: source.to_owned(),
            at,
        })
    }

    /// Gives back an attempt that succeeded (or was never judged): only
    /// failures count.
    pub(crate) fn succeeded(&self, attempt: Attempt) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = st.all.iter().position(|t| *t == attempt.at) {
            st.all.remove(i);
        }
        if let Some(s) = st.sources.get_mut(&attempt.source) {
            if let Some(i) = s.failures.iter().position(|t| *t == attempt.at) {
                s.failures.remove(i);
            }
            if s.failures.is_empty() {
                st.sources.remove(&attempt.source);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limiter(per_source: u32, global: u32) -> PairingLimiter {
        PairingLimiter::new(&Limits {
            pairing_attempts_source: per_source,
            pairing_attempts_global: global,
            ..Limits::default()
        })
    }

    #[test]
    fn attempts_are_counted_when_they_begin() {
        let l = limiter(3, 100);
        // Three attempts in flight at once use up the source's allowance
        // before any of them has been judged.
        let a = l.begin("s").expect("first");
        let _b = l.begin("s").expect("second");
        let _c = l.begin("s").expect("third");
        assert_eq!(l.begin("s").unwrap_err(), Refused::Source);
        // A success gives its attempt back; failures stay counted.
        l.succeeded(a);
        assert!(l.begin("s").is_ok());
        assert!(l.begin("s").is_err());
    }

    #[test]
    fn one_source_cannot_lock_out_another() {
        let l = limiter(5, 20);
        for _ in 0..25 {
            let _ = l.begin("10.0.0.66");
        }
        assert_eq!(l.begin("10.0.0.66").unwrap_err(), Refused::Source);
        assert!(l.begin("10.0.0.7").is_ok());
    }

    #[test]
    fn past_the_global_limit_only_fresh_sources_try_once() {
        let l = limiter(5, 4);
        for s in ["a", "a", "b", "b"] {
            l.begin(s).unwrap();
        }
        assert_eq!(l.begin("a").unwrap_err(), Refused::Global);
        assert!(l.begin("c").is_ok());
        assert_eq!(l.begin("c").unwrap_err(), Refused::Global);
    }

    #[test]
    fn sources() {
        let p = |a: &str| source_of(&PeerInfo::network(Some(a.to_owned())));
        assert_eq!(p("10.1.2.3:4000"), "10.1.2.3");
        assert_eq!(p("10.1.2.3:4001"), p("[::ffff:10.1.2.3]:9"));
        assert_eq!(p("127.0.0.1:5"), p("[::1]:6"));
        assert_eq!(p("[2001:db8:1:2::5]:1"), p("[2001:db8:1:2::9]:1"));
        assert_ne!(p("[2001:db8:1:2::5]:1"), p("[2001:db8:1:3::5]:1"));
        assert_eq!(source_of(&PeerInfo::network(None)), "unknown");
        assert_eq!(source_of(&PeerInfo::trusted_local()), "local");
    }
}
