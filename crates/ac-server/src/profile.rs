//! Process-wide, bounded counters for development builds. No allocation,
//! logging or profiler locks on the hot paths after RPC table initialization.
//! Relaxed counters give approximate snapshots while work is in flight.

use std::collections::HashMap;
use std::future::poll_fn;
use std::io::Write;
use std::ops::{Deref, DerefMut};
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use ac_protocol::methods::CLIENT_METHODS;

macro_rules! counters {
    ($table:ident, $ty:ident, $($name:ident),+ $(,)?) => {
        $(pub(crate) static $name: LazyLock<$ty> = LazyLock::new($ty::default);)+
        static $table: &[(&str, &LazyLock<$ty>)] = &[$((stringify!($name), &$name)),+];
    };
}

counters!(
    WORK,
    Work,
    ACTOR_COMMAND,
    DRIVER_EVENT,
    ACTOR_REPLY,
    STORE_QUEUE,
    STORE_CALL,
    CHECKPOINT_BEFORE,
    CHECKPOINT_AFTER,
    CHECKPOINT_CHANGES,
    COMMIT,
    PUBLISH,
    RESPONSE,
    OTHER_RPC
);
counters!(
    LOCKS,
    Lock,
    HUB,
    FEED,
    CONNECTIONS,
    OUTBOUND,
    IDEMPOTENCY,
    ARRANGE,
    TURN_DIGESTS,
    BINDINGS,
    PROBE
);

static RPC: LazyLock<HashMap<&str, Work>> = LazyLock::new(|| {
    CLIENT_METHODS
        .iter()
        .map(|m| (m.name, Work::default()))
        .collect()
});

pub(crate) fn rpc(method: &str) -> &'static Work {
    RPC.get(method).unwrap_or(&OTHER_RPC)
}

#[derive(Default)]
struct Times {
    total: AtomicU64,
    max: AtomicU64,
}

impl Times {
    fn record(&self, elapsed: Duration) {
        let ns = elapsed.as_nanos() as u64;
        self.total.fetch_add(ns, Relaxed);
        self.max.fetch_max(ns, Relaxed);
    }
}

#[derive(Default)]
pub(crate) struct Work {
    calls: AtomicU64,
    wall: Times,
    busy: Times,
}

impl Work {
    /// Measure polls separately from time suspended at await points.
    pub(crate) async fn measure<F: Future>(&self, future: F) -> F::Output {
        let _timer = self.start();
        let mut future = pin!(future);
        poll_fn(|cx| {
            let start = Instant::now();
            let poll = future.as_mut().poll(cx);
            self.busy.record(start.elapsed());
            poll
        })
        .await
    }

    pub(crate) fn start(&self) -> Timer<'_> {
        Timer(self, Instant::now())
    }
}

pub(crate) struct Timer<'a>(&'a Work, Instant);

impl Drop for Timer<'_> {
    fn drop(&mut self) {
        self.0.wall.record(self.1.elapsed());
        self.0.calls.fetch_add(1, Relaxed);
    }
}

#[derive(Default)]
pub(crate) struct Lock {
    acquisitions: AtomicU64,
    contended: AtomicU64,
    wait: Times,
    hold: Times,
}

impl Lock {
    fn acquired<G>(&self, guard: G, waiting: Option<Instant>) -> Guard<'_, G> {
        let start = Instant::now();
        if let Some(since) = waiting {
            self.wait.record(start - since);
            self.contended.fetch_add(1, Relaxed);
        }
        self.acquisitions.fetch_add(1, Relaxed);
        Guard {
            guard,
            _hold: Hold(&self.hold, start),
        }
    }

    pub(crate) fn lock<'a, T>(&'a self, mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
        match mutex.try_lock() {
            Ok(g) => self.acquired(g, None),
            Err(TryLockError::Poisoned(e)) => self.acquired(e.into_inner(), None),
            Err(TryLockError::WouldBlock) => {
                let start = Instant::now();
                self.acquired(
                    mutex.lock().unwrap_or_else(PoisonError::into_inner),
                    Some(start),
                )
            }
        }
    }

    pub(crate) async fn lock_owned<T>(
        &self,
        mutex: &Arc<tokio::sync::Mutex<T>>,
    ) -> Guard<'_, tokio::sync::OwnedMutexGuard<T>> {
        match mutex.clone().try_lock_owned() {
            Ok(g) => self.acquired(g, None),
            Err(_) => {
                let start = Instant::now();
                self.acquired(mutex.clone().lock_owned().await, Some(start))
            }
        }
    }

    pub(crate) async fn lock_async<'a, T>(
        &'a self,
        mutex: &'a tokio::sync::Mutex<T>,
    ) -> Guard<'a, tokio::sync::MutexGuard<'a, T>> {
        match mutex.try_lock() {
            Ok(g) => self.acquired(g, None),
            Err(_) => {
                let start = Instant::now();
                self.acquired(mutex.lock().await, Some(start))
            }
        }
    }
}

pub(crate) type MutexGuard<'a, T> = Guard<'a, std::sync::MutexGuard<'a, T>>;

pub(crate) struct Guard<'a, G> {
    guard: G,
    // Fields drop in order. Release the real lock before updating hold times.
    _hold: Hold<'a>,
}

struct Hold<'a>(&'a Times, Instant);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.0.record(self.1.elapsed());
    }
}

impl<G: Deref> Deref for Guard<'_, G> {
    type Target = G::Target;
    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl<G: DerefMut> DerefMut for Guard<'_, G> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard
    }
}

fn ms(ns: &AtomicU64) -> f64 {
    ns.load(Relaxed) as f64 / 1_000_000.0
}

fn render(mut out: impl Write) -> std::io::Result<()> {
    writeln!(out, "[agentcode profile] cumulative, milliseconds")?;
    let mut work: Vec<_> = WORK
        .iter()
        .map(|&(name, w)| (name, &**w))
        .chain(RPC.iter().map(|(&name, w)| (name, w)))
        .filter(|(_, w)| w.calls.load(Relaxed) > 0)
        .collect();
    work.sort_by_cached_key(|(_, w)| std::cmp::Reverse(w.wall.total.load(Relaxed)));
    writeln!(
        out,
        "{:>9} {:>11} {:>10} {:>11} {:>10}  operation",
        "calls", "wall", "max_wall", "in_poll", "max_poll"
    )?;
    for (name, w) in work {
        write!(
            out,
            "{:9} {:11.3} {:10.3}",
            w.calls.load(Relaxed),
            ms(&w.wall.total),
            ms(&w.wall.max),
        )?;
        if w.busy.total.load(Relaxed) == 0 {
            writeln!(out, " {:>11} {:>10}  {name}", "-", "-")?;
        } else {
            writeln!(
                out,
                " {:11.3} {:10.3}  {name}",
                ms(&w.busy.total),
                ms(&w.busy.max)
            )?;
        }
    }
    let mut locks = LOCKS.to_vec();
    locks.sort_by_cached_key(|(_, l)| std::cmp::Reverse(l.wait.total.load(Relaxed)));
    writeln!(
        out,
        "{:>9} {:>9} {:>11} {:>10} {:>11} {:>10}  lock",
        "acquired", "contended", "wait", "max_wait", "held", "max_held"
    )?;
    for (name, l) in locks {
        let count = l.acquisitions.load(Relaxed);
        if count > 0 {
            writeln!(
                out,
                "{count:9} {:9} {:11.3} {:10.3} {:11.3} {:10.3}  {name}",
                l.contended.load(Relaxed),
                ms(&l.wait.total),
                ms(&l.wait.max),
                ms(&l.hold.total),
                ms(&l.hold.max)
            )?;
        }
    }
    Ok(())
}

pub(crate) fn report() {
    let mut buf = Vec::new();
    if render(&mut buf).is_ok() {
        let _ = std::io::stderr().write_all(&buf);
    }
}

pub(crate) async fn periodic() {
    loop {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let _ = tokio::task::spawn_blocking(report).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_waiters_count_as_contended() {
        let stats = Lock::default();
        let mutex = tokio::sync::Mutex::new(0);
        let first = stats.lock_async(&mutex).await;
        let mut waiter = pin!(stats.lock_async(&mutex));
        assert!(futures::poll!(&mut waiter).is_pending());
        drop(first);
        let mut second = waiter.await;
        *second += 1;
        drop(second);
        assert_eq!(*mutex.try_lock().unwrap(), 1);
        assert_eq!(stats.acquisitions.load(Relaxed), 2);
        assert_eq!(stats.contended.load(Relaxed), 1);
        assert!(stats.wait.total.load(Relaxed) > 0);
        assert!(stats.hold.total.load(Relaxed) >= stats.hold.max.load(Relaxed));
    }

    #[test]
    fn sync_lock_recovers_after_poison() {
        let mutex = Mutex::new(0);
        let stats = Lock::default();
        let _ = std::panic::catch_unwind(|| {
            let mut guard = stats.lock(&mutex);
            *guard += 1;
            panic!("poison");
        });
        assert!(mutex.is_poisoned());
        assert_eq!(*stats.lock(&mutex), 1);
        assert_eq!(stats.acquisitions.load(Relaxed), 2);
        assert_eq!(stats.contended.load(Relaxed), 0);
    }

    #[tokio::test]
    async fn report_uses_only_known_method_names() {
        let work = rpc("sensitive-unknown-method");
        assert_eq!(
            work.measure(async {
                tokio::task::yield_now().await;
                7
            })
            .await,
            7
        );
        let mut buf = Vec::new();
        render(&mut buf).unwrap();
        let report = String::from_utf8(buf).unwrap();
        assert!(report.contains("OTHER_RPC"));
        assert!(!report.contains("sensitive-unknown-method"));
    }
}
