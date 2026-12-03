//! Log lines a peer can cause, at most once per interval.
//!
//! Some events are logged on a peer's say-so (a connection closed to make
//! room, a refused Origin). A peer that repeats them thousands of times a
//! second must not grow the server log without bound, so each such line
//! goes through a [`Throttle`], which says when to log and how many were
//! left out since.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

/// How often a throttled line may be logged by default.
pub(crate) const LOG_EVERY: Duration = Duration::from_secs(60);

/// Lets one event through per interval and counts the rest.
#[derive(Debug)]
pub(crate) struct Throttle {
    every: Duration,
    /// When the last line was logged, and events since.
    state: Mutex<(Option<Instant>, u64)>,
}

impl Throttle {
    pub(crate) const fn new(every: Duration) -> Self {
        Self {
            every,
            state: Mutex::new((None, 0)),
        }
    }

    /// Counts one event. `Some(n)` means log it now, mentioning the `n`
    /// events left out since the last line.
    pub(crate) fn hit(&self) -> Option<u64> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        match st.0 {
            Some(at) if now.duration_since(at) < self.every => {
                st.1 = st.1.saturating_add(1);
                None
            }
            _ => {
                let skipped = st.1;
                *st = (Some(now), 0);
                Some(skipped)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn one_line_per_interval_with_the_count_left_out() {
        let t = Throttle::new(Duration::from_secs(60));
        assert_eq!(t.hit(), Some(0));
        for _ in 0..1000 {
            assert_eq!(t.hit(), None);
        }
        tokio::time::advance(Duration::from_secs(61)).await;
        assert_eq!(t.hit(), Some(1000));
        assert_eq!(t.hit(), None);
    }
}
