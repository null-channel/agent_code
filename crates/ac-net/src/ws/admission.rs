//! Which connections the WebSocket listener serves: two pools, so that
//! peers without a token can never crowd out peers with one.
//!
//! Every TCP connection starts *pending*: through the TLS handshake, its
//! HTTP requests and, once upgraded, until the peer's `initialize`
//! succeeds. Pending connections have their own small pool
//! ([`super::WsServerConfig::max_unauthenticated`]), and a non-loopback
//! source address may hold only a few of them
//! ([`super::WsServerConfig::max_unauthenticated_per_source`]; an IPv6
//! source is its /64).
//!
//! A new connection is never refused for want of room. When its source is
//! at its own cap, that source's oldest pending connection is closed; when
//! the pool is full, the oldest pending connection of the source holding
//! the most is closed. A peer that opens connections and never
//! authenticates therefore displaces its own first, and holding a place
//! needs a fresh connection faster than a real client can finish its
//! handshake, not a few idle sockets. Pending connections also end at the
//! handshake deadline.
//!
//! A connection whose `initialize` succeeds moves to the authenticated
//! pool ([`super::WsServerConfig::max_connections`]), which pending
//! connections never use.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::throttle::{LOG_EVERY, Throttle};

/// Where a connection comes from, for the per-source cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    /// Any loopback address. Every local user shares it, so it has no cap
    /// of its own (only the pool's).
    Loopback,
    /// One IPv4 address (an IPv4-mapped IPv6 address counts as IPv4).
    V4(Ipv4Addr),
    /// One IPv6 /64: a single host usually holds a whole /64.
    V6([u16; 4]),
}

impl Source {
    pub(crate) fn of(ip: IpAddr) -> Self {
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
            v4 @ IpAddr::V4(_) => v4,
        };
        if ip.is_loopback() {
            return Self::Loopback;
        }
        match ip {
            IpAddr::V4(v4) => Self::V4(v4),
            IpAddr::V6(v6) => {
                let s = v6.segments();
                Self::V6([s[0], s[1], s[2], s[3]])
            }
        }
    }
}

struct Entry {
    source: Source,
    evict: CancellationToken,
}

/// Pending connections, oldest first (sequence numbers only grow).
#[derive(Default)]
struct Pool {
    next: u64,
    entries: BTreeMap<u64, Entry>,
}

impl Pool {
    /// The pending connection to close so that one more from `source` fits,
    /// if one must be closed.
    fn victim(&self, source: Source, max_pending: usize, max_per_source: usize) -> Option<u64> {
        if source != Source::Loopback {
            let mut mine = self.entries.iter().filter(|(_, e)| e.source == source);
            if mine.clone().count() >= max_per_source {
                return mine.next().map(|(seq, _)| *seq);
            }
        }
        if self.entries.len() < max_pending {
            return None;
        }
        // Per source: how many, and its oldest.
        let mut by_source: HashMap<Source, (usize, u64)> = HashMap::new();
        for (seq, e) in &self.entries {
            by_source.entry(e.source).or_insert((0, *seq)).0 += 1;
        }
        by_source
            .into_values()
            .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|(_, oldest)| oldest)
    }
}

/// The listener's two pools.
pub(crate) struct Admission {
    pool: Mutex<Pool>,
    max_pending: usize,
    max_per_source: usize,
    authenticated: Arc<Semaphore>,
    /// Closing to make room is logged at most once a minute: a peer can
    /// cause it thousands of times a second.
    evict_log: Throttle,
}

impl Admission {
    /// Caps of zero are raised to one.
    pub(crate) fn new(
        max_pending: usize,
        max_per_source: usize,
        max_authenticated: usize,
    ) -> Arc<Self> {
        Arc::new(Self {
            pool: Mutex::default(),
            max_pending: max_pending.max(1),
            max_per_source: max_per_source.max(1),
            authenticated: Arc::new(Semaphore::new(max_authenticated.max(1))),
            evict_log: Throttle::new(LOG_EVERY),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Pool> {
        self.pool.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Admits a new connection from `remote` to the pending pool, closing
    /// another pending connection first when there is no room.
    pub(crate) fn admit(self: &Arc<Self>, remote: SocketAddr) -> Pending {
        let source = Source::of(remote.ip());
        let mut pool = self.lock();
        if let Some(seq) = pool.victim(source, self.max_pending, self.max_per_source)
            && let Some(victim) = pool.entries.remove(&seq)
        {
            if let Some(also) = self.evict_log.hit() {
                tracing::info!(
                    %remote,
                    ?victim.source,
                    also,
                    "too many unauthenticated connections; closing the oldest \
                     (`also`: times since the last such line)"
                );
            }
            victim.evict.cancel();
        }
        let seq = pool.next;
        pool.next += 1;
        let evict = CancellationToken::new();
        pool.entries.insert(
            seq,
            Entry {
                source,
                evict: evict.clone(),
            },
        );
        Pending {
            admission: Arc::clone(self),
            seq,
            evict,
            accepted: Instant::now(),
        }
    }

    /// Removes a pending connection; `false` when it was already gone
    /// (closed to make room).
    fn remove(&self, seq: u64) -> bool {
        self.lock().entries.remove(&seq).is_some()
    }

    #[cfg(test)]
    fn pending(&self) -> usize {
        self.lock().entries.len()
    }
}

/// Why a pending connection could not become authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// It was closed to make room for another connection meanwhile.
    Evicted,
    /// The authenticated pool is full.
    Full,
}

/// A place in the pending pool. Dropping it frees the place.
pub(crate) struct Pending {
    admission: Arc<Admission>,
    seq: u64,
    evict: CancellationToken,
    accepted: Instant,
}

impl fmt::Debug for Pending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pending")
            .field("seq", &self.seq)
            .finish_non_exhaustive()
    }
}

impl Pending {
    /// Cancelled when this connection is closed to make room.
    pub(crate) fn evicted(&self) -> CancellationToken {
        self.evict.clone()
    }

    /// When the TCP connection was accepted.
    pub(crate) fn accepted(&self) -> Instant {
        self.accepted
    }

    /// Moves the connection to the authenticated pool.
    pub(crate) fn promote(self) -> Result<OwnedSemaphorePermit, Refused> {
        if !self.admission.remove(self.seq) {
            return Err(Refused::Evicted);
        }
        Arc::clone(&self.admission.authenticated)
            .try_acquire_owned()
            .map_err(|_| Refused::Full)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.admission.remove(self.seq);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn sources() {
        assert_eq!(Source::of("127.0.0.2".parse().unwrap()), Source::Loopback);
        assert_eq!(Source::of("::1".parse().unwrap()), Source::Loopback);
        assert_eq!(
            Source::of("::ffff:10.0.0.1".parse().unwrap()),
            Source::of("10.0.0.1".parse().unwrap())
        );
        assert_eq!(
            Source::of("2001:db8:1:2::5".parse().unwrap()),
            Source::of("2001:db8:1:2:ffff::9".parse().unwrap())
        );
        assert_ne!(
            Source::of("2001:db8:1:2::5".parse().unwrap()),
            Source::of("2001:db8:1:3::5".parse().unwrap())
        );
    }

    /// A peer that opens connections in a loop makes every one of them
    /// close another; that is logged once a minute, not once each, so it
    /// cannot grow the server log without bound.
    #[tokio::test(start_paused = true)]
    async fn closing_to_make_room_is_logged_once_a_minute() {
        let a = Admission::new(1, 1, 1);
        let _held: Vec<_> = (0..100)
            .map(|i| a.admit(addr(&format!("127.0.0.1:{i}"))))
            .collect();
        tokio::time::advance(Duration::from_secs(61)).await;
        // 99 closed: the first logged, 98 left out.
        assert_eq!(a.evict_log.hit(), Some(98));
    }

    #[test]
    fn a_full_source_displaces_its_own_oldest() {
        let a = Admission::new(10, 2, 10);
        let first = a.admit(addr("10.0.0.1:1"));
        let other = a.admit(addr("10.0.0.2:1"));
        let second = a.admit(addr("10.0.0.1:2"));
        let third = a.admit(addr("10.0.0.1:3"));
        assert!(first.evicted().is_cancelled());
        assert!(!second.evicted().is_cancelled());
        assert!(!third.evicted().is_cancelled());
        assert!(!other.evicted().is_cancelled());
        assert_eq!(a.pending(), 3);
    }

    #[test]
    fn a_full_pool_displaces_the_busiest_sources_oldest() {
        let a = Admission::new(4, 10, 10);
        let owner = a.admit(addr("10.0.0.9:1"));
        let flood: Vec<_> = (0..3)
            .map(|i| a.admit(addr(&format!("10.0.0.1:{i}"))))
            .collect();
        let newcomer = a.admit(addr("10.0.0.7:1"));
        assert!(flood[0].evicted().is_cancelled());
        assert!(!owner.evicted().is_cancelled());
        assert!(!newcomer.evicted().is_cancelled());
        // Loopback has no per-source cap, but the pool still makes room.
        let local: Vec<_> = (0..8)
            .map(|i| a.admit(addr(&format!("127.0.0.1:{i}"))))
            .collect();
        assert_eq!(a.pending(), 4);
        assert!(local[7..].iter().all(|p| !p.evicted().is_cancelled()));
    }

    #[test]
    fn promotion_frees_the_pending_place_and_respects_the_cap() {
        let a = Admission::new(4, 4, 1);
        let p = a.admit(addr("10.0.0.1:1"));
        let permit = p.promote().unwrap();
        assert_eq!(a.pending(), 0);
        let q = a.admit(addr("10.0.0.1:2"));
        assert_eq!(q.promote().unwrap_err(), Refused::Full);
        drop(permit);
        let r = a.admit(addr("10.0.0.1:3"));
        assert!(r.promote().is_ok());
    }

    #[test]
    fn an_evicted_connection_cannot_be_promoted() {
        let a = Admission::new(1, 4, 4);
        let p = a.admit(addr("10.0.0.1:1"));
        let _q = a.admit(addr("10.0.0.2:1"));
        assert!(p.evicted().is_cancelled());
        assert_eq!(p.promote().unwrap_err(), Refused::Evicted);
    }
}
