//! Plain lookups of turns, items and requests.

use ac_protocol::model::{Item, Request, Turn};
use ac_protocol::{RequestId, SessionId, TurnId};

use crate::codec::uint;
use crate::error::{Error, Result};
use crate::handle::Store;
use crate::rows::{self, collect_data, item_from_data, request_from_data, turn_from_data};

impl Store {
    /// Every item of a turn, any status, in creation order.
    pub async fn turn_items(&self, turn_id: TurnId) -> Result<Vec<Item>> {
        self.read(move |c| {
            collect_data(
                c,
                "SELECT id, data FROM item WHERE turn_id = ?1 ORDER BY pos",
                [turn_id.as_str()],
                item_from_data,
            )
        })
        .await
    }

    /// Items of a session stored with status `in_progress`, in creation
    /// order (for example to mark them cancelled after a restart).
    pub async fn in_progress_items(&self, session_id: SessionId) -> Result<Vec<Item>> {
        self.read(move |c| {
            collect_data(
                c,
                "SELECT id, data FROM item WHERE session_id = ?1 AND status = 'in_progress' \
                 ORDER BY pos",
                [session_id.as_str()],
                item_from_data,
            )
        })
        .await
    }

    /// One turn.
    pub async fn turn(&self, turn_id: TurnId) -> Result<Option<Turn>> {
        self.read(move |c| Ok(rows::load_turn(c, &turn_id)?.map(|(t, _)| t)))
            .await
    }

    /// Every turn of a session, oldest first, rewound turns included.
    pub async fn session_turns(&self, session_id: SessionId) -> Result<Vec<Turn>> {
        self.read(move |c| {
            collect_data(
                c,
                "SELECT id, data FROM turn WHERE session_id = ?1 ORDER BY idx",
                [session_id.as_str()],
                turn_from_data,
            )
        })
        .await
    }

    /// The index the next turn must take: one more than the highest index
    /// ever stored in the session (rewound turns included; indexes are never
    /// reused). 0 for a session without turns.
    pub async fn next_turn_index(&self, session_id: SessionId) -> Result<u32> {
        self.read(move |c| {
            let max: Option<i64> = c
                .prepare_cached("SELECT MAX(idx) FROM turn WHERE session_id = ?1")?
                .query_row([session_id.as_str()], |r| r.get(0))?;
            match max {
                None => Ok(0),
                Some(m) => {
                    let m = uint("turn", session_id.as_str(), m)?;
                    u32::try_from(m + 1)
                        .map_err(|_| Error::corrupt("turn", &session_id, "turn index overflow"))
                }
            }
        })
        .await
    }

    /// One request.
    pub async fn request(&self, request_id: RequestId) -> Result<Option<Request>> {
        self.read(move |c| rows::load_request(c, &request_id)).await
    }

    /// Every open request of a session, oldest first.
    pub async fn open_requests(&self, session_id: SessionId) -> Result<Vec<Request>> {
        self.read(move |c| {
            collect_data(
                c,
                "SELECT id, data FROM request WHERE session_id = ?1 AND status = 'open' \
                 ORDER BY created_ms, id",
                [session_id.as_str()],
                request_from_data,
            )
        })
        .await
    }
}
