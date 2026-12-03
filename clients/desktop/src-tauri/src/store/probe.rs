//! Finding out whether the credential store works, off the start-up path.
//!
//! Asking the Secret Service can block for a long time (a service that is
//! registered on the bus but hung, or one that is being activated). The
//! window must not wait for that, so the probe runs on its own thread from
//! the moment the app starts, and only the first use of a token waits for it,
//! for at most a time limit. When the limit passes first, tokens go to the
//! private file for the rest of the run, and a late answer is ignored.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::secrets::{Keychain, SecretStoreKind};

/// How long a first use of a token waits for the probe.
pub const PROBE_LIMIT: Duration = Duration::from_secs(3);

enum State {
    Pending,
    Ready(Option<Arc<dyn Keychain>>),
}

/// The credential store, once a probe has said whether there is one.
pub struct KeychainProbe {
    state: Mutex<State>,
    done: Condvar,
    deadline: Instant,
}

impl KeychainProbe {
    /// A probe that has already answered.
    pub fn ready(keychain: Option<Box<dyn Keychain>>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State::Ready(keychain.map(Arc::from))),
            done: Condvar::new(),
            deadline: Instant::now(),
        })
    }

    /// Runs `probe` on a thread of its own; [`get`](Self::get) waits for it
    /// until `limit` from now.
    pub fn spawn(
        probe: impl FnOnce() -> Option<Box<dyn Keychain>> + Send + 'static,
        limit: Duration,
    ) -> Arc<Self> {
        let this = Arc::new(Self {
            state: Mutex::new(State::Pending),
            done: Condvar::new(),
            deadline: Instant::now() + limit,
        });
        let shared = Arc::clone(&this);
        let spawned = std::thread::Builder::new()
            .name("credential-store-probe".into())
            .spawn(move || {
                let found = probe();
                shared.settle(found.map(Arc::from), false);
            });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "cannot probe the credential store; tokens go to a private file");
            this.settle(None, true);
        }
        this
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // The state is a plain value; a panic elsewhere cannot leave it half-written.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the answer unless one was recorded already (a late probe after
    /// the time limit changes nothing).
    fn settle(&self, keychain: Option<Arc<dyn Keychain>>, timed_out: bool) {
        let mut state = self.lock();
        if let State::Pending = *state {
            if timed_out {
                tracing::info!(
                    "the credential store did not answer in time; tokens go to a private file"
                );
            }
            *state = State::Ready(keychain);
            self.done.notify_all();
        }
    }

    /// The credential store, waiting for the probe until its time limit.
    pub fn get(&self) -> Option<Arc<dyn Keychain>> {
        let mut state = self.lock();
        loop {
            if let State::Ready(k) = &*state {
                return k.clone();
            }
            let now = Instant::now();
            if now >= self.deadline {
                drop(state);
                self.settle(None, true);
                state = self.lock();
                continue;
            }
            state = self
                .done
                .wait_timeout(state, self.deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Where new tokens go, without waiting: `None` while the probe runs.
    pub fn peek(&self) -> Option<SecretStoreKind> {
        match &*self.lock() {
            State::Pending => None,
            State::Ready(Some(_)) => Some(SecretStoreKind::Keychain),
            State::Ready(None) => Some(SecretStoreKind::File),
        }
    }
}
