//! Typed errors.

use std::fmt;

/// Everything a store call can fail with.
///
/// Variants a caller is expected to branch on are explicit (`NotFound`,
/// `WrongSession`, `SchemaTooNew`, ...). Low-level SQLite failures are wrapped
/// in [`DbError`] so that the contract does not expose the `rusqlite` version.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The database was written by a newer version of this crate. Nothing
    /// was changed; upgrade the server or point it at another database.
    #[error(
        "database schema version {found} is newer than this build supports ({supported}); refusing to open it"
    )]
    SchemaTooNew {
        /// The schema version found in the file.
        found: i64,
        /// The newest schema version this build knows.
        supported: i64,
    },
    /// Applying a migration failed. The database is unchanged (each
    /// migration runs in a transaction).
    #[error("migration failed: {0}")]
    Migration(String),
    /// A row read from disk could not be decoded (bad JSON, an id with the
    /// wrong prefix, a number out of range). The row is left as it is.
    #[error("corrupt {table} row `{key}`: {reason}")]
    Corrupt {
        /// The table the row is in.
        table: &'static str,
        /// The row's key, for logs.
        key: String,
        /// What was wrong with it.
        reason: String,
    },
    /// A value could not be serialised for storage.
    #[error("cannot encode {what}: {reason}")]
    Encode {
        /// What was being encoded.
        what: &'static str,
        /// The serialiser's message.
        reason: String,
    },
    /// The thing a call refers to does not exist.
    #[error("{kind} `{id}` not found")]
    NotFound {
        /// What was looked up: `session`, `turn`, `item`, `project`, ...
        kind: &'static str,
        /// The id that was looked up.
        id: String,
    },
    /// A batch touched a turn, item, request, event or usage row that belongs
    /// to another session than the batch's.
    #[error("{kind} `{id}` belongs to session `{actual}`, not to the batch's session `{expected}`")]
    WrongSession {
        /// What was written.
        kind: &'static str,
        /// Its id.
        id: String,
        /// The batch's session.
        expected: String,
        /// The session it actually belongs to.
        actual: String,
    },
    /// A batch tried to append an ephemeral (or unknown) event type. Only
    /// durable events are stored and sequenced.
    #[error("event type `{event_type}` is not a durable event and cannot be stored")]
    NotDurable {
        /// The event type that was rejected.
        event_type: String,
    },
    /// A write would violate a uniqueness rule, for example a second turn
    /// with the same index in a session or a project root added twice.
    #[error("conflict: {0}")]
    Conflict(String),
    /// A project still has sessions and cannot be removed.
    #[error("project `{0}` still has sessions")]
    ProjectInUse(String),
    /// A paging cursor was not produced by this store or is malformed.
    #[error("invalid cursor `{0}`")]
    InvalidCursor(String),
    /// An argument is out of range (for example a negative count).
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    /// Creating the database directory failed.
    #[error("cannot create database directory: {0}")]
    Io(#[from] std::io::Error),
    /// SQLite reported an error.
    #[error(transparent)]
    Database(#[from] DbError),
    /// The store's worker threads are gone (the store was shut down, or a
    /// worker died). The call did nothing.
    #[error("the store is closed")]
    Closed,
    /// A store worker panicked while running this call. The transaction was
    /// rolled back. This is a bug in `ac-store`.
    #[error("internal store error: {0}")]
    Internal(String),
}

/// Shorthand for `Result<T, ac_store::Error>`.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// An error reported by SQLite, opaque so that the `rusqlite` version is not
/// part of the contract.
pub struct DbError(rusqlite::Error);

impl DbError {
    /// True when SQLite gave up waiting for a lock (`SQLITE_BUSY` or
    /// `SQLITE_LOCKED`). Telemetry counts these as `db_busy`.
    pub fn is_busy(&self) -> bool {
        matches!(
            self.0.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        )
    }

    /// True for a constraint violation (unique, foreign key, check).
    pub fn is_constraint(&self) -> bool {
        matches!(
            self.0.sqlite_error_code(),
            Some(rusqlite::ErrorCode::ConstraintViolation)
        )
    }
}

impl fmt::Debug for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sqlite: {}", self.0)
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(DbError(e))
    }
}

impl Error {
    /// True when the error is SQLite lock contention (see
    /// [`DbError::is_busy`]).
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Database(e) if e.is_busy())
    }

    pub(crate) fn not_found(kind: &'static str, id: impl fmt::Display) -> Self {
        Self::NotFound {
            kind,
            id: id.to_string(),
        }
    }

    pub(crate) fn corrupt(
        table: &'static str,
        key: impl fmt::Display,
        reason: impl fmt::Display,
    ) -> Self {
        Self::Corrupt {
            table,
            key: key.to_string(),
            reason: reason.to_string(),
        }
    }
}
