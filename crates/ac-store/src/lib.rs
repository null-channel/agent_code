//! `ac-store`: the server's SQLite persistence.
//!
//! Owner: F4 (contract crate, read-only to other builders). Governed by
//! `docs/architecture.md` section 6, `docs/protocol.md` sections 5 to 8 and
//! `docs/metrics.md` sections 1.3 and 2.
//!
//! The store keeps the protocol's own types ([`ac_protocol`]): it takes and
//! returns `Session`, `Turn`, `Item`, `Request`, `Event`, `UsageRow`,
//! `TokenInfo` and so on, and defines no parallel model.
//!
//! # Concurrency model
//!
//! A [`Store`] is a cheap-to-clone handle to a set of worker threads that own
//! the SQLite connections:
//!
//! - **One writer thread** with the only read-write connection. Every write
//!   call (a [`SessionBatch`] commit, a token insert, a prune, ...) is queued
//!   to it and runs as one `IMMEDIATE` transaction. Writes from all sessions
//!   are therefore serialised and commit one at a time, in the order the
//!   calls were made; there is never lock contention between writers.
//! - **Reader threads** (four by default), each with a read-only connection,
//!   take read calls from a shared queue. With WAL mode a reader never waits
//!   for the writer, and every read call runs in one read transaction, so it
//!   sees a consistent snapshot of committed data and nothing from a batch
//!   that has not committed (or that rolled back).
//! - Every public method is `async` and only enqueues work and awaits a
//!   oneshot reply, so calling the store never blocks an async runtime
//!   thread, and the futures work on any executor. A future dropped before
//!   completion does not cancel a write already queued: it still commits or
//!   rolls back as a whole.
//! - A panic inside a worker call is caught; the transaction rolls back and
//!   the call returns [`Error::Internal`]. The worker keeps serving.
//!
//! Guarantees that follow:
//!
//! 1. A batch is atomic: all of it is visible to readers, or none of it.
//! 2. Event sequence numbers are assigned inside the batch's transaction from
//!    the session's stored `last_seq`: per session they start at 1, increase
//!    by one per event, never repeat and never skip, however many actors
//!    commit concurrently (including several committing to one session).
//! 3. A read that returns `last_seq = n` reflects exactly the batches that
//!    produced events up to `n`.
//!
//! [`Store::open_in_memory`] gives a private in-memory database for tests.
//! It runs the same migrations and code; its reads are served by the writer
//! thread (an in-memory database cannot be shared across connections in WAL
//! mode), which affects throughput but not results.
//!
//! # Areas
//!
//! - [`SessionBatch`] and [`Store::commit`]: the write path for sessions,
//!   turns, items, requests, events, usage rows and driver-local ids
//!   ([`Store::driver_ids`] reads the latter back).
//! - [`history`]: snapshots ([`Store::snapshot`]), pages
//!   ([`Store::items_page`]) and single items.
//! - [`events`]: replay after a sequence number ([`Store::events_after`]) and
//!   pruning.
//! - Projects and sessions: lookups, [`Store::list_sessions`],
//!   [`Store::delete_session`].
//! - [`usage`]: [`Store::usage_summary`], [`Store::usage_turns`] and the
//!   [`UsageTotals`] rules.
//! - [`auth`]: tokens by secret hash and single-use pairing codes.
//! - [`idempotency`]: records for `idempotency_key`.
//! - [`settings`]: typed settings, telemetry counters and the report log.
//! - [`schema`]: the tables and the migration rules.

mod batch;
mod codec;
mod driver_ids;
mod error;
mod handle;
mod lookups;
mod rows;
mod sessions;
mod totals;

pub mod auth;
pub mod events;
pub mod history;
pub mod idempotency;
pub mod schema;
pub mod settings;
pub mod usage;

pub use auth::{NewToken, PairingGrant, Redeem, SecretHash, TokenCheck};
pub use batch::{Committed, SessionBatch};
pub use driver_ids::DriverIds;
pub use error::{DbError, Error, Result};
pub use events::{EventRetention, Replay};
pub use handle::{Location, Store, StoreOptions};
pub use history::{ImageData, ItemsPage, PageCursor, SnapshotData, Window};
pub use idempotency::{IDEMPOTENCY_RETENTION, Idempotency, Recorded};
pub use schema::SCHEMA_VERSION;
pub use settings::SettingKey;
pub use totals::UsageTotals;
