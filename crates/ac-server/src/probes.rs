//! The disabled expansions are the original operations. In particular no
//! call to a wrapper function, metric name or extra future survives.

#[cfg(server_profiling)]
pub(crate) use crate::profile::MutexGuard;
#[cfg(not(server_profiling))]
pub(crate) use std::sync::MutexGuard;

macro_rules! profile_lock {
    ($site:ident, $mutex:expr) => {{
        #[cfg(server_profiling)]
        {
            $crate::profile::$site.lock(&$mutex)
        }
        #[cfg(not(server_profiling))]
        {
            $mutex
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }
    }};
}
pub(crate) use profile_lock;

macro_rules! profile_async_lock {
    ($site:ident, $mutex:expr) => {{
        #[cfg(server_profiling)]
        {
            $crate::profile::$site.lock_async(&$mutex).await
        }
        #[cfg(not(server_profiling))]
        {
            $mutex.lock().await
        }
    }};
}
pub(crate) use profile_async_lock;

macro_rules! profile_future {
    ($site:expr, $future:expr) => {{
        #[cfg(server_profiling)]
        {
            $site.measure($future).await
        }
        #[cfg(not(server_profiling))]
        {
            $future.await
        }
    }};
}
pub(crate) use profile_future;
