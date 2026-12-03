//! Driver-local ids of turns and requests.
//!
//! A driver names turns and requests with its own ids. The server keeps the
//! mapping so that after a restart it can still fork at a turn, rewind, and
//! answer a resumable request. The ids are set through
//! [`SessionBatch::set_driver_turn_id`](crate::SessionBatch::set_driver_turn_id)
//! and
//! [`SessionBatch::set_driver_request_id`](crate::SessionBatch::set_driver_request_id)
//! and read back with [`Store::driver_ids`]. They are not part of the
//! protocol's `Turn` or `Request` and are never sent to clients. Replacing a
//! turn or request with `put_turn` or `put_request` keeps its driver id.

use std::collections::BTreeMap;

use ac_protocol::{RequestId, SessionId, TurnId};
use rusqlite::{OptionalExtension, Transaction, params};

use crate::codec::id;
use crate::error::{Error, Result};
use crate::handle::Store;

/// The driver-local ids stored for one session's turns and requests. A turn
/// or request without one is absent from its map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverIds {
    /// Driver turn id by turn id.
    pub turns: BTreeMap<TurnId, String>,
    /// Driver request id by request id.
    pub requests: BTreeMap<RequestId, String>,
}

/// Sets (or with `None` clears) a turn's driver id. The turn must exist in
/// session `sid`.
pub(crate) fn set_turn(
    tx: &Transaction<'_>,
    sid: &SessionId,
    tid: &TurnId,
    driver_id: Option<&str>,
) -> Result<()> {
    let owner: Option<String> = tx
        .prepare_cached("SELECT session_id FROM turn WHERE id = ?1")?
        .query_row([tid.as_str()], |r| r.get(0))
        .optional()?;
    check_owner("turn", tid.as_str(), sid, owner)?;
    tx.prepare_cached("UPDATE turn SET driver_turn_id = ?2 WHERE id = ?1")?
        .execute(params![tid.as_str(), driver_id])?;
    Ok(())
}

/// Sets (or with `None` clears) a request's driver id. The request must
/// exist in session `sid`.
pub(crate) fn set_request(
    tx: &Transaction<'_>,
    sid: &SessionId,
    rid: &RequestId,
    driver_id: Option<&str>,
) -> Result<()> {
    let owner: Option<String> = tx
        .prepare_cached("SELECT session_id FROM request WHERE id = ?1")?
        .query_row([rid.as_str()], |r| r.get(0))
        .optional()?;
    check_owner("request", rid.as_str(), sid, owner)?;
    tx.prepare_cached("UPDATE request SET driver_request_id = ?2 WHERE id = ?1")?
        .execute(params![rid.as_str(), driver_id])?;
    Ok(())
}

fn check_owner(
    kind: &'static str,
    key: &str,
    expected: &SessionId,
    owner: Option<String>,
) -> Result<()> {
    match owner {
        None => Err(Error::not_found(kind, key)),
        Some(actual) if actual == expected.as_str() => Ok(()),
        Some(actual) => Err(Error::WrongSession {
            kind,
            id: key.to_owned(),
            expected: expected.to_string(),
            actual,
        }),
    }
}

impl Store {
    /// The driver-local ids of a session's turns and requests (rewound turns
    /// included). Turns and requests without one are absent from the maps.
    /// [`Error::NotFound`] when the session does not exist.
    pub async fn driver_ids(&self, session_id: SessionId) -> Result<DriverIds> {
        self.read(move |c| {
            let exists: Option<i64> = c
                .prepare_cached("SELECT 1 FROM session WHERE id = ?1")?
                .query_row([session_id.as_str()], |r| r.get(0))
                .optional()?;
            if exists.is_none() {
                return Err(Error::not_found("session", &session_id));
            }
            let mut out = DriverIds::default();
            let mut st = c.prepare_cached(
                "SELECT id, driver_turn_id FROM turn \
                 WHERE session_id = ?1 AND driver_turn_id IS NOT NULL",
            )?;
            let mut rows = st.query([session_id.as_str()])?;
            while let Some(r) = rows.next()? {
                let key: String = r.get(0)?;
                out.turns.insert(id("turn", &key, &key)?, r.get(1)?);
            }
            let mut st = c.prepare_cached(
                "SELECT id, driver_request_id FROM request \
                 WHERE session_id = ?1 AND driver_request_id IS NOT NULL",
            )?;
            let mut rows = st.query([session_id.as_str()])?;
            while let Some(r) = rows.next()? {
                let key: String = r.get(0)?;
                out.requests.insert(id("request", &key, &key)?, r.get(1)?);
            }
            Ok(out)
        })
        .await
    }
}
