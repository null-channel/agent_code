//! The schema and its migrations.
//!
//! Migrations run on open, each in its own transaction, tracked in SQLite's
//! `user_version`. Opening a database whose `user_version` is newer than
//! [`SCHEMA_VERSION`] fails with [`Error::SchemaTooNew`] before anything is
//! written.
//!
//! Conventions:
//!
//! - Timestamps are `INTEGER` milliseconds since the Unix epoch (`*_ms`).
//! - Columns used for filtering, ordering or joins are real columns. The
//!   full protocol value (a `Turn`, `Item` or `Request`) is kept as JSON in
//!   `data`, so kind-specific bodies, unknown variants and unknown enum
//!   values reload exactly as written. The real columns are derived from the
//!   same value on every write.
//! - Rows that belong to a session cascade on its deletion, except
//!   `usage_turn`, which has no foreign key so that usage can outlive the
//!   session (`usage.keep_after_delete`).

use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};

use crate::error::{Error, Result};

const V1: &str = r#"
CREATE TABLE project (
    id          TEXT PRIMARY KEY NOT NULL,
    root        TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL,
    git         INTEGER NOT NULL,
    created_ms  INTEGER NOT NULL
);

CREATE TABLE session (
    id            TEXT PRIMARY KEY NOT NULL,
    project_id    TEXT NOT NULL REFERENCES project(id) ON DELETE RESTRICT,
    agent_id      TEXT NOT NULL,
    title         TEXT,
    status        TEXT NOT NULL,
    archived      INTEGER NOT NULL DEFAULT 0,
    error         TEXT,
    workspace     TEXT NOT NULL,
    config        TEXT NOT NULL,
    capabilities  TEXT NOT NULL,
    usage         TEXT NOT NULL,
    rate_limit    TEXT,
    forked_from   TEXT,
    resume_token  TEXT,
    last_seq      INTEGER NOT NULL DEFAULT 0,
    pruned_seq    INTEGER NOT NULL DEFAULT 0,
    created_ms    INTEGER NOT NULL,
    updated_ms    INTEGER NOT NULL
);
CREATE INDEX session_by_updated ON session(updated_ms DESC, id DESC);
CREATE INDEX session_by_project ON session(project_id, updated_ms DESC);

CREATE TABLE turn (
    id          TEXT PRIMARY KEY NOT NULL,
    session_id  TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    idx         INTEGER NOT NULL,
    status      TEXT NOT NULL,
    started_ms  INTEGER NOT NULL,
    rewound_ms  INTEGER,
    bytes       INTEGER NOT NULL,
    data        TEXT NOT NULL,
    UNIQUE (session_id, idx)
);

CREATE TABLE item (
    pos           INTEGER PRIMARY KEY,
    id            TEXT NOT NULL UNIQUE,
    session_id    TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    turn_id       TEXT NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    parent_id     TEXT,
    kind          TEXT NOT NULL,
    status        TEXT NOT NULL,
    created_ms    INTEGER NOT NULL,
    completed_ms  INTEGER,
    bytes         INTEGER NOT NULL,
    data          TEXT NOT NULL
);
CREATE INDEX item_by_session ON item(session_id, pos);
CREATE INDEX item_by_turn ON item(turn_id, pos);

CREATE TABLE request (
    id           TEXT PRIMARY KEY NOT NULL,
    session_id   TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    turn_id      TEXT REFERENCES turn(id) ON DELETE CASCADE,
    item_id      TEXT,
    kind         TEXT NOT NULL,
    status       TEXT NOT NULL,
    created_ms   INTEGER NOT NULL,
    resolved_ms  INTEGER,
    bytes        INTEGER NOT NULL,
    data         TEXT NOT NULL
);
CREATE INDEX request_by_session ON request(session_id, status);
CREATE INDEX request_by_turn ON request(turn_id);

CREATE TABLE event (
    session_id  TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    seq         INTEGER NOT NULL,
    ts_ms       INTEGER NOT NULL,
    type        TEXT NOT NULL,
    bytes       INTEGER NOT NULL,
    data        TEXT NOT NULL,
    PRIMARY KEY (session_id, seq)
) WITHOUT ROWID;
CREATE INDEX event_by_ts ON event(ts_ms);

CREATE TABLE usage_turn (
    id                   INTEGER PRIMARY KEY,
    turn_id              TEXT,
    session_id           TEXT NOT NULL,
    project_id           TEXT NOT NULL,
    agent_id             TEXT NOT NULL,
    driver               TEXT NOT NULL,
    model                TEXT,
    purpose              TEXT NOT NULL,
    started_ms           INTEGER NOT NULL,
    tokens_input         INTEGER,
    tokens_output        INTEGER,
    tokens_cache_read    INTEGER,
    tokens_cache_write   INTEGER,
    tokens_reasoning     INTEGER,
    cost_amount          REAL,
    cost_currency        TEXT,
    cost_source          TEXT,
    billing              TEXT,
    duration_total_ms    INTEGER,
    duration_working_ms  INTEGER,
    duration_waiting_ms  INTEGER,
    tool_calls           INTEGER,
    files_changed        INTEGER,
    lines_added          INTEGER,
    lines_removed        INTEGER,
    context_used         INTEGER,
    context_size         INTEGER,
    models               TEXT
);
CREATE UNIQUE INDEX usage_one_row_per_turn ON usage_turn(turn_id) WHERE purpose = 'turn';
CREATE INDEX usage_by_started ON usage_turn(started_ms DESC, id DESC);
CREATE INDEX usage_by_session ON usage_turn(session_id);

CREATE TABLE token (
    id            TEXT PRIMARY KEY NOT NULL,
    name          TEXT NOT NULL,
    scopes        TEXT NOT NULL,
    secret_hash   TEXT NOT NULL UNIQUE,
    created_ms    INTEGER NOT NULL,
    last_used_ms  INTEGER,
    expires_ms    INTEGER
);

CREATE TABLE pairing_code (
    code_hash   TEXT PRIMARY KEY NOT NULL,
    scopes      TEXT NOT NULL,
    name        TEXT,
    created_ms  INTEGER NOT NULL,
    expires_ms  INTEGER NOT NULL
);

CREATE TABLE idempotency (
    key            TEXT PRIMARY KEY NOT NULL,
    method         TEXT NOT NULL,
    params_digest  TEXT NOT NULL,
    result         TEXT NOT NULL,
    created_ms     INTEGER NOT NULL
);
CREATE INDEX idempotency_by_created ON idempotency(created_ms);

CREATE TABLE setting (
    key    TEXT PRIMARY KEY NOT NULL,
    value  TEXT NOT NULL
);

CREATE TABLE telemetry_counter (
    day    TEXT NOT NULL,
    name   TEXT NOT NULL,
    value  INTEGER NOT NULL,
    PRIMARY KEY (day, name)
) WITHOUT ROWID;

CREATE TABLE telemetry_report (
    id       INTEGER PRIMARY KEY,
    sent_ms  INTEGER NOT NULL,
    report   TEXT NOT NULL
);
"#;

/// Driver-local ids of turns and requests, so the server can fork at a turn,
/// rewind and answer a resumable request after a restart. Absent (`NULL`)
/// when the driver gave none.
const V2: &str = r#"
ALTER TABLE turn ADD COLUMN driver_turn_id TEXT;
ALTER TABLE request ADD COLUMN driver_request_id TEXT;
"#;

/// Whether a person has marked a project trusted, so the server loads its
/// own `.agentcode/` files. Every existing project starts untrusted.
const V3: &str = r#"
ALTER TABLE project ADD COLUMN trusted INTEGER NOT NULL DEFAULT 0;
"#;

/// Whether a person archived a project, and its place among the projects
/// (`NULL` until they are arranged). Every existing project starts
/// unarchived, without a position.
const V4: &str = r#"
ALTER TABLE project ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project ADD COLUMN position INTEGER;
"#;

const MIGRATION_LIST: &[M<'static>] = &[
    M::up(V1).foreign_key_check(),
    M::up(V2),
    M::up(V3),
    M::up(V4),
];

/// The schema version this build writes. Databases with a higher
/// `user_version` are refused with [`Error::SchemaTooNew`].
pub const SCHEMA_VERSION: i64 = 4;

/// Every table the store creates, for documentation and tests.
pub const TABLES: &[&str] = &[
    "project",
    "session",
    "turn",
    "item",
    "request",
    "event",
    "usage_turn",
    "token",
    "pairing_code",
    "idempotency",
    "setting",
    "telemetry_counter",
    "telemetry_report",
];

/// Brings `conn` to [`SCHEMA_VERSION`], refusing newer databases.
pub(crate) fn migrate(conn: &mut Connection) -> Result<()> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if found > SCHEMA_VERSION {
        return Err(Error::SchemaTooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    Migrations::from_slice(MIGRATION_LIST)
        .to_latest(conn)
        .map_err(|e| Error::Migration(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_valid_and_version_matches() {
        assert!(Migrations::from_slice(MIGRATION_LIST).validate().is_ok());
        assert_eq!(MIGRATION_LIST.len() as i64, SCHEMA_VERSION);
    }

    /// A version 1 database with turns and requests upgrades in place; the
    /// existing rows have no driver ids.
    #[test]
    fn v1_database_upgrades_to_driver_id_columns() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        Migrations::from_slice(MIGRATION_LIST)
            .to_version(&mut conn, 1)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO project VALUES ('prj_1', '/p', 'p', 1, 0);
             INSERT INTO session (id, project_id, agent_id, status, workspace, config,
                 capabilities, usage, created_ms, updated_ms)
                 VALUES ('ses_1', 'prj_1', 'a', 'idle', '{}', '{}', '{}', '{}', 0, 0);
             INSERT INTO turn VALUES ('trn_1', 'ses_1', 0, 'completed', 0, NULL, 2, '{}');
             INSERT INTO request (id, session_id, turn_id, kind, status, created_ms, bytes, data)
                 VALUES ('req_1', 'ses_1', 'trn_1', 'permission', 'open', 0, 2, '{}');",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        let ids: (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT t.driver_turn_id, r.driver_request_id FROM turn t, request r",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(ids, (None, None));
    }

    /// A version 2 database upgrades in place and every existing project is
    /// untrusted.
    #[test]
    fn v2_database_upgrades_with_every_project_untrusted() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        Migrations::from_slice(MIGRATION_LIST)
            .to_version(&mut conn, 2)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO project VALUES ('prj_1', '/p', 'p', 1, 0);
             INSERT INTO project VALUES ('prj_2', '/q', 'q', 0, 1);",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        let trusted: Vec<(String, bool)> = conn
            .prepare("SELECT id, trusted FROM project ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            trusted,
            [("prj_1".to_owned(), false), ("prj_2".to_owned(), false)]
        );
    }

    /// A version 3 database upgrades in place: every existing project is
    /// unarchived and has no position, and its trusted flag is kept.
    #[test]
    fn v3_database_upgrades_with_every_project_unarchived_and_unplaced() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        Migrations::from_slice(MIGRATION_LIST)
            .to_version(&mut conn, 3)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO project VALUES ('prj_1', '/p', 'p', 1, 0, 1);
             INSERT INTO project VALUES ('prj_2', '/q', 'q', 0, 1, 0);",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        let rows: Vec<(String, bool, bool, Option<u32>)> = conn
            .prepare("SELECT id, trusted, archived, position FROM project ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                ("prj_1".to_owned(), true, false, None),
                ("prj_2".to_owned(), false, false, None)
            ]
        );
    }
}
