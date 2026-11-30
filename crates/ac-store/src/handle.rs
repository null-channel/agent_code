//! The [`Store`] handle and its worker threads.
//!
//! See the crate documentation, section "Concurrency model".

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use tokio::sync::oneshot;

use crate::error::{Error, Result};
use crate::schema;

/// Options for [`Store::open_with`].
#[derive(Debug, Clone)]
pub struct StoreOptions {
    /// Number of reader threads (each with its own connection). At least 1.
    /// Default 4.
    pub readers: usize,
    /// How long a connection waits for a lock before failing with a busy
    /// error. Default 5 seconds. With one writer this only matters for WAL
    /// checkpoints and for other processes opening the same file.
    pub busy_timeout: Duration,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            readers: 4,
            busy_timeout: Duration::from_secs(5),
        }
    }
}

type Job = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

/// A handle to the database. Cheap to clone; every clone talks to the same
/// worker threads. The workers stop when the last handle is dropped, after
/// finishing the calls already queued.
///
/// Every method is `async` and never blocks the calling thread: the work runs
/// on the store's own threads and the result comes back over a oneshot
/// channel, so the futures can be awaited on any executor (Tokio or
/// otherwise). Dropping a future does not cancel a write that was already
/// queued; it still commits or rolls back as a whole.
#[derive(Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

struct Inner {
    writer: mpsc::Sender<Job>,
    /// `None` in memory mode: reads go to the writer thread.
    readers: Option<mpsc::Sender<Job>>,
    location: Location,
}

/// Where a store's data lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// A database file.
    File(PathBuf),
    /// Process memory; gone when the last handle is dropped.
    Memory,
}

static MEMORY_COUNTER: AtomicU64 = AtomicU64::new(0);

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("location", &self.inner.location)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Opens (creating if needed) the database at `path` with default
    /// options, creating parent directories, enabling WAL and foreign keys,
    /// and running migrations.
    ///
    /// Fails with [`Error::SchemaTooNew`] when the file was written by a
    /// newer schema version.
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(path, StoreOptions::default()).await
    }

    /// Like [`Store::open`], with options.
    pub async fn open_with(path: impl AsRef<Path>, options: StoreOptions) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let (tx, rx) = oneshot::channel();
        // Opening and migrating touch the disk; do it off the caller's thread.
        thread::Builder::new()
            .name("ac-store-open".into())
            .spawn(move || {
                let _ = tx.send(Self::open_blocking(path, options));
            })?;
        rx.await
            .map_err(|_| Error::Internal("open thread died".into()))?
    }

    fn open_blocking(path: PathBuf, options: StoreOptions) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut writer = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        configure(&writer, &options)?;
        let mode: String = writer.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(Error::Migration(format!(
                "could not enable WAL mode (journal_mode is `{mode}`)"
            )));
        }
        writer.pragma_update(None, "synchronous", "NORMAL")?;
        schema::migrate(&mut writer)?;

        let mut reader_conns = Vec::new();
        for _ in 0..options.readers.max(1) {
            let c = Connection::open_with_flags(
                &path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            configure(&c, &options)?;
            c.pragma_update(None, "query_only", true)?;
            reader_conns.push(c);
        }

        let writer_tx = spawn_worker("ac-store-writer", writer)?;
        let (read_tx, read_rx) = mpsc::channel::<Job>();
        let read_rx = Arc::new(Mutex::new(read_rx));
        for (i, conn) in reader_conns.into_iter().enumerate() {
            spawn_reader(format!("ac-store-reader-{i}"), conn, Arc::clone(&read_rx))?;
        }
        Ok(Self {
            inner: Arc::new(Inner {
                writer: writer_tx,
                readers: Some(read_tx),
                location: Location::File(path),
            }),
        })
    }

    /// Opens a private in-memory database, for tests in this and other
    /// crates. It runs the same migrations and the same code paths as a file
    /// database; the one difference is that reads are served by the writer
    /// thread (SQLite cannot share an in-memory database between connections
    /// in WAL mode), which changes performance but not results: a read still
    /// sees only committed batches.
    pub async fn open_in_memory() -> Result<Self> {
        let (tx, rx) = oneshot::channel();
        thread::Builder::new()
            .name("ac-store-open".into())
            .spawn(move || {
                let _ = tx.send(Self::open_memory_blocking());
            })?;
        rx.await
            .map_err(|_| Error::Internal("open thread died".into()))?
    }

    fn open_memory_blocking() -> Result<Self> {
        let n = MEMORY_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut conn = Connection::open_with_flags(
            format!("file:ac-store-mem-{n}?mode=memory"),
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        configure(&conn, &StoreOptions::default())?;
        schema::migrate(&mut conn)?;
        let writer_tx = spawn_worker("ac-store-memory", conn)?;
        Ok(Self {
            inner: Arc::new(Inner {
                writer: writer_tx,
                readers: None,
                location: Location::Memory,
            }),
        })
    }

    /// Where this store's data lives.
    pub fn location(&self) -> &Location {
        &self.inner.location
    }

    /// Runs `f` in an `IMMEDIATE` transaction on the writer thread. Commits
    /// when `f` returns `Ok`, rolls back otherwise (and on panic).
    pub(crate) async fn write<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>) -> Result<T> + Send + 'static,
    {
        run(&self.inner.writer, move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let out = f(&tx)?;
            tx.commit()?;
            Ok(out)
        })
        .await
    }

    /// Runs `f` in a read transaction (a consistent snapshot of committed
    /// data) on a reader thread.
    pub(crate) async fn read<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>) -> Result<T> + Send + 'static,
    {
        let sender = self.inner.readers.as_ref().unwrap_or(&self.inner.writer);
        run(sender, move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
            let out = f(&tx);
            // A read transaction has nothing to commit; dropping rolls back.
            drop(tx);
            out
        })
        .await
    }
}

fn configure(conn: &Connection, options: &StoreOptions) -> Result<()> {
    conn.busy_timeout(options.busy_timeout)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}

async fn run<T, F>(sender: &mpsc::Sender<Job>, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
{
    let (tx, rx) = oneshot::channel();
    let job: Job = Box::new(move |conn| {
        let out = catch_unwind(AssertUnwindSafe(|| f(conn))).unwrap_or_else(|panic| {
            let msg = panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "worker panicked".to_owned());
            Err(Error::Internal(msg))
        });
        let _ = tx.send(out);
    });
    sender.send(job).map_err(|_| Error::Closed)?;
    rx.await.map_err(|_| Error::Closed)?
}

fn spawn_worker(name: &str, mut conn: Connection) -> Result<mpsc::Sender<Job>> {
    let (tx, rx) = mpsc::channel::<Job>();
    thread::Builder::new().name(name.into()).spawn(move || {
        while let Ok(job) = rx.recv() {
            job(&mut conn);
        }
    })?;
    Ok(tx)
}

fn spawn_reader(
    name: String,
    mut conn: Connection,
    rx: Arc<Mutex<mpsc::Receiver<Job>>>,
) -> Result<()> {
    thread::Builder::new().name(name).spawn(move || {
        loop {
            let job = {
                let Ok(guard) = rx.lock() else { return };
                match guard.recv() {
                    Ok(job) => job,
                    Err(_) => return,
                }
            };
            job(&mut conn);
        }
    })?;
    Ok(())
}
