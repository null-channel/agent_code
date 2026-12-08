//! Reading and writing single rows of the session tables. Synchronous
//! helpers that run inside a transaction on a worker thread.

use ac_protocol::model::{Item, Project, Request, Session, SessionSummary, Turn};
use ac_protocol::{ItemId, RequestId, SessionId, TurnId};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::codec::{byte_len, from_json, from_json_opt, id, ms, to_json, ts, uint};
use crate::error::{Error, Result};

// ---------------------------------------------------------------- projects

pub(crate) fn project_from_row(r: &Row<'_>) -> Result<Project> {
    let key: String = r.get("id")?;
    Ok(Project {
        id: id("project", &key, &key)?,
        root: r.get("root")?,
        name: r.get("name")?,
        git: r.get("git")?,
        created_at: ts("project", &key, r.get("created_ms")?)?,
        trusted: r.get("trusted")?,
        archived: r.get("archived")?,
        position: r.get("position")?,
        // Not stored: the server computes these when it answers.
        local_config: false,
        remote: None,
        machine_id: None,
    })
}

// ---------------------------------------------------------------- sessions

pub(crate) const SESSION_COLS: &str = "id, project_id, agent_id, title, status, archived, error, \
    workspace, config, capabilities, usage, rate_limit, forked_from, last_seq, created_ms, updated_ms";

pub(crate) const SUMMARY_COLS: &str =
    "id, project_id, agent_id, title, status, archived, workspace, created_ms, updated_ms";

pub(crate) fn session_from_row(r: &Row<'_>) -> Result<Session> {
    let key: String = r.get("id")?;
    let k = key.as_str();
    let t = "session";
    let status: String = r.get("status")?;
    Ok(Session {
        id: id(t, k, k)?,
        project_id: id(t, k, &r.get::<_, String>("project_id")?)?,
        agent_id: r.get::<_, String>("agent_id")?.as_str().into(),
        title: r.get("title")?,
        status: status.as_str().into(),
        archived: r.get("archived")?,
        workspace: from_json(t, k, &r.get::<_, String>("workspace")?)?,
        config: from_json(t, k, &r.get::<_, String>("config")?)?,
        capabilities: from_json(t, k, &r.get::<_, String>("capabilities")?)?,
        usage: from_json(t, k, &r.get::<_, String>("usage")?)?,
        last_seq: uint(t, k, r.get("last_seq")?)?,
        error: r.get("error")?,
        rate_limit: from_json_opt(t, k, r.get("rate_limit")?)?,
        forked_from: from_json_opt(t, k, r.get("forked_from")?)?,
        created_at: ts(t, k, r.get("created_ms")?)?,
        updated_at: ts(t, k, r.get("updated_ms")?)?,
    })
}

pub(crate) fn summary_from_row(r: &Row<'_>) -> Result<SessionSummary> {
    let key: String = r.get("id")?;
    let k = key.as_str();
    let t = "session";
    let status: String = r.get("status")?;
    Ok(SessionSummary {
        id: id(t, k, k)?,
        project_id: id(t, k, &r.get::<_, String>("project_id")?)?,
        agent_id: r.get::<_, String>("agent_id")?.as_str().into(),
        title: r.get("title")?,
        status: status.as_str().into(),
        archived: r.get("archived")?,
        workspace: from_json(t, k, &r.get::<_, String>("workspace")?)?,
        created_at: ts(t, k, r.get("created_ms")?)?,
        updated_at: ts(t, k, r.get("updated_ms")?)?,
    })
}

pub(crate) fn load_session(c: &Connection, sid: &SessionId) -> Result<Option<Session>> {
    let sql = format!("SELECT {SESSION_COLS} FROM session WHERE id = ?1");
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query([sid.as_str()])?;
    match rows.next()? {
        Some(r) => session_from_row(r).map(Some),
        None => Ok(None),
    }
}

pub(crate) fn require_session(c: &Connection, sid: &SessionId) -> Result<Session> {
    load_session(c, sid)?.ok_or_else(|| Error::not_found("session", sid))
}

/// Inserts or replaces a session's fields. `last_seq`, the event-pruning
/// mark and the resume token are owned by the store and never taken from
/// `s`.
pub(crate) fn write_session(c: &Connection, s: &Session) -> Result<()> {
    let sql = "INSERT INTO session (id, project_id, agent_id, title, status, archived, error, \
        workspace, config, capabilities, usage, rate_limit, forked_from, created_ms, updated_ms) \
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
        ON CONFLICT(id) DO UPDATE SET project_id = excluded.project_id, \
        agent_id = excluded.agent_id, title = excluded.title, status = excluded.status, \
        archived = excluded.archived, error = excluded.error, workspace = excluded.workspace, \
        config = excluded.config, capabilities = excluded.capabilities, usage = excluded.usage, \
        rate_limit = excluded.rate_limit, forked_from = excluded.forked_from, \
        created_ms = excluded.created_ms, updated_ms = excluded.updated_ms";
    let rate_limit = s
        .rate_limit
        .as_ref()
        .map(|r| to_json("rate limit", r))
        .transpose()?;
    let forked = s
        .forked_from
        .as_ref()
        .map(|f| to_json("fork origin", f))
        .transpose()?;
    c.prepare_cached(sql)?.execute(params![
        s.id.as_str(),
        s.project_id.as_str(),
        s.agent_id.as_str(),
        s.title,
        s.status.as_str(),
        s.archived,
        s.error,
        to_json("workspace", &s.workspace)?,
        to_json("session config", &s.config)?,
        to_json("capabilities", &s.capabilities)?,
        to_json("usage", &s.usage)?,
        rate_limit,
        forked,
        ms(s.created_at),
        ms(s.updated_at),
    ])?;
    Ok(())
}

// ------------------------------------------------------------------- turns

pub(crate) fn turn_from_data(key: &str, data: &str) -> Result<Turn> {
    from_json("turn", key, data)
}

pub(crate) fn load_turn(c: &Connection, tid: &TurnId) -> Result<Option<(Turn, i64)>> {
    let mut st = c.prepare_cached("SELECT data, bytes FROM turn WHERE id = ?1")?;
    let row: Option<(String, i64)> = st
        .query_row([tid.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    row.map(|(d, b)| Ok((turn_from_data(tid.as_str(), &d)?, b)))
        .transpose()
}

pub(crate) fn turn_session(c: &Connection, tid: &TurnId) -> Result<Option<String>> {
    Ok(
        c.prepare_cached("SELECT session_id FROM turn WHERE id = ?1")?
            .query_row([tid.as_str()], |r| r.get(0))
            .optional()?,
    )
}

pub(crate) fn write_turn(c: &Connection, t: &Turn) -> Result<()> {
    let data = to_json("turn", t)?;
    let sql = "INSERT INTO turn (id, session_id, idx, status, started_ms, rewound_ms, bytes, data) \
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
        ON CONFLICT(id) DO UPDATE SET idx = excluded.idx, status = excluded.status, \
        started_ms = excluded.started_ms, rewound_ms = excluded.rewound_ms, \
        bytes = excluded.bytes, data = excluded.data";
    c.prepare_cached(sql)?
        .execute(params![
            t.id.as_str(),
            t.session_id.as_str(),
            i64::from(t.index),
            t.status.as_str(),
            ms(t.started_at),
            t.rewound_at.map(ms),
            byte_len(&data),
            data,
        ])
        .map_err(|e| unique_to_conflict(e, || format!("turn index {} is taken", t.index)))?;
    Ok(())
}

// ------------------------------------------------------------------- items

pub(crate) fn item_from_data(key: &str, data: &str) -> Result<Item> {
    from_json("item", key, data)
}

pub(crate) fn load_item(c: &Connection, iid: &ItemId) -> Result<Option<(Item, String)>> {
    let mut st = c.prepare_cached("SELECT data, session_id FROM item WHERE id = ?1")?;
    let row: Option<(String, String)> = st
        .query_row([iid.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    row.map(|(d, s)| Ok((item_from_data(iid.as_str(), &d)?, s)))
        .transpose()
}

/// Inserts or updates an item. A new item takes the next position in
/// creation order; an update keeps its position.
pub(crate) fn write_item(c: &Connection, session: &SessionId, it: &Item) -> Result<()> {
    let data = to_json("item", it)?;
    let sql = "INSERT INTO item (id, session_id, turn_id, parent_id, kind, status, created_ms, \
        completed_ms, bytes, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
        ON CONFLICT(id) DO UPDATE SET turn_id = excluded.turn_id, parent_id = excluded.parent_id, \
        kind = excluded.kind, status = excluded.status, created_ms = excluded.created_ms, \
        completed_ms = excluded.completed_ms, bytes = excluded.bytes, data = excluded.data";
    c.prepare_cached(sql)?.execute(params![
        it.id.as_str(),
        session.as_str(),
        it.turn_id.as_str(),
        it.parent_id.as_ref().map(ItemId::as_str),
        it.body.tag(),
        it.status.as_str(),
        ms(it.created_at),
        it.completed_at.map(ms),
        byte_len(&data),
        data,
    ])?;
    Ok(())
}

// ---------------------------------------------------------------- requests

pub(crate) fn request_from_data(key: &str, data: &str) -> Result<Request> {
    from_json("request", key, data)
}

pub(crate) fn load_request(c: &Connection, rid: &RequestId) -> Result<Option<Request>> {
    let mut st = c.prepare_cached("SELECT data FROM request WHERE id = ?1")?;
    let row: Option<String> = st.query_row([rid.as_str()], |r| r.get(0)).optional()?;
    row.map(|d| request_from_data(rid.as_str(), &d)).transpose()
}

pub(crate) fn write_request(c: &Connection, rq: &Request) -> Result<()> {
    let data = to_json("request", rq)?;
    let sql = "INSERT INTO request (id, session_id, turn_id, item_id, kind, status, created_ms, \
        resolved_ms, bytes, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
        ON CONFLICT(id) DO UPDATE SET turn_id = excluded.turn_id, item_id = excluded.item_id, \
        kind = excluded.kind, status = excluded.status, created_ms = excluded.created_ms, \
        resolved_ms = excluded.resolved_ms, bytes = excluded.bytes, data = excluded.data";
    c.prepare_cached(sql)?.execute(params![
        rq.id.as_str(),
        rq.session_id.as_str(),
        rq.turn_id.as_ref().map(TurnId::as_str),
        rq.item_id.as_ref().map(ItemId::as_str),
        rq.body.tag(),
        rq.status.as_str(),
        ms(rq.created_at),
        rq.resolved_at.map(ms),
        byte_len(&data),
        data,
    ])?;
    Ok(())
}

/// Reads one `data` column per row and decodes it.
pub(crate) fn collect_data<T>(
    c: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
    decode: impl Fn(&str, &str) -> Result<T>,
) -> Result<Vec<T>> {
    let mut st = c.prepare_cached(sql)?;
    let mut rows = st.query(params)?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let key: String = r.get(0)?;
        let data: String = r.get(1)?;
        out.push(decode(&key, &data)?);
    }
    Ok(out)
}

/// Maps a unique-constraint failure to [`Error::Conflict`].
pub(crate) fn unique_to_conflict(e: rusqlite::Error, msg: impl FnOnce() -> String) -> Error {
    if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
        Error::Conflict(msg())
    } else {
        Error::from(e)
    }
}
