//! [`Db`]: how the server calls the store.
//!
//! Every store call runs on Tokio's blocking pool (the store's future only
//! awaits a reply from the store's own worker threads, so it is driven with
//! a small executor there). This keeps the async runtime free, and it also
//! tells a paused test clock that work is in progress: Tokio does not
//! auto-advance time while a blocking task runs, so a timer elsewhere never
//! fires early just because the server is waiting for SQLite.

use std::future::Future;
use std::sync::Arc;

use ac_protocol::ErrorObject;
use ac_store::Store;

use crate::error::store_error;
use crate::services::Observer;

/// A handle to the store for the server's own use. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Db {
    store: Store,
    /// Told when the database reports busy or locked.
    observer: Option<Arc<dyn Observer>>,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db")
            .field("store", &self.store)
            .finish_non_exhaustive()
    }
}

impl Db {
    pub(crate) fn new(store: Store) -> Self {
        Self {
            store,
            observer: None,
        }
    }

    /// A handle that reports busy errors to `observer`.
    pub(crate) fn with_observer(store: Store, observer: Arc<dyn Observer>) -> Self {
        Self {
            store,
            observer: Some(observer),
        }
    }

    /// Runs one store call (or several in sequence) on the blocking pool.
    pub(crate) async fn run<T, F, Fut>(&self, f: F) -> Result<T, ac_store::Error>
    where
        F: FnOnce(Store) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, ac_store::Error>>,
        T: Send + 'static,
    {
        let store = self.store.clone();
        #[cfg(server_profiling)]
        let queued = crate::profile::STORE_QUEUE.start();
        let r = match tokio::task::spawn_blocking(move || {
            #[cfg(server_profiling)]
            drop(queued);
            #[cfg(server_profiling)]
            let _timer = crate::profile::STORE_CALL.start();
            futures::executor::block_on(f(store))
        })
        .await
        {
            Ok(r) => r,
            Err(e) => Err(ac_store::Error::Internal(format!("store task failed: {e}"))),
        };
        if let (Err(e), Some(o)) = (&r, &self.observer)
            && e.is_busy()
        {
            o.db_busy();
        }
        r
    }

    /// Like [`Db::run`], with the error mapped for a client.
    pub(crate) async fn rpc<T, F, Fut>(&self, f: F) -> Result<T, ErrorObject>
    where
        F: FnOnce(Store) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, ac_store::Error>>,
        T: Send + 'static,
    {
        self.run(f).await.map_err(store_error)
    }
}
