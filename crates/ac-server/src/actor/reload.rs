//! Reloading the actor's state from the store after a commit failed.
//!
//! The actor changes its memory before it commits. When a commit fails
//! (the store is broken, or the session was deleted underneath it), the
//! memory no longer matches what is stored, so the actor reads the stored
//! state back instead of carrying on with the mismatch. A turn the store
//! does not show as running is dropped and its driver session closed, so
//! no work goes on that nothing records. When the session is gone, or the
//! store cannot be read, the actor stops; the next use loads it afresh.

use ac_protocol::model::TurnStatus;

use super::{Actor, OpenRequest};

impl Actor {
    pub(super) async fn reload(&mut self) {
        let id = self.sid.clone();
        let loaded = self
            .shared
            .db
            .run(move |s| async move {
                let Some(session) = s.session(id.clone()).await? else {
                    return Ok(None);
                };
                let turns = s.session_turns(id.clone()).await?;
                let next = s.next_turn_index(id.clone()).await?;
                let open = s.open_requests(id.clone()).await?;
                let ids = s.driver_ids(id).await?;
                Ok(Some((session, turns, next, open, ids)))
            })
            .await;
        let (session, turns, next, open, ids) = match loaded {
            Ok(Some(x)) => x,
            Ok(None) => {
                tracing::warn!(session = %self.sid, "the session is gone from the store; stopping");
                // The turn may have changed the project's own files.
                if let Some(mut rt) = self.turn.take() {
                    let _ = self.settle_config(rt.config.take()).await;
                }
                self.requests.clear();
                self.items.clear();
                self.stop = true;
                return;
            }
            Err(e) => {
                tracing::error!(session = %self.sid, error = %e, "reloading the session failed; stopping");
                self.stop = true;
                return;
            }
        };
        tracing::warn!(session = %self.sid, "a commit failed; reloaded the session from the store");
        let running_stored = self.turn.as_ref().is_some_and(|rt| {
            turns
                .iter()
                .any(|t| t.id == rt.turn.id && t.status == TurnStatus::Running)
        });
        if self.turn.is_some() && !running_stored {
            // Dropped without a notice (nothing records the turn), but a
            // change it made to the project's own files still suspends
            // trust.
            let config = self.turn.take().and_then(|mut rt| rt.config.take());
            if let Some(link) = self.driver.take() {
                link.close(self.timeout()).await;
            }
            let _ = self.settle_config(config).await;
            self.item_ids.clear();
        }
        self.items
            .retain(|_, i| turns.iter().any(|t| t.id == i.turn_id));
        self.session = session;
        self.next_index = self.next_index.max(next);
        self.last_turn = turns
            .iter()
            .rev()
            .find(|t| !t.is_rewound())
            .map(|t| t.id.clone());
        self.driver_turns = ids.turns.into_iter().collect();
        self.requests = open
            .into_iter()
            .map(|r| {
                let driver_id = ids.requests.get(&r.id).cloned();
                (
                    r.id.clone(),
                    OpenRequest {
                        access: None,
                        request: r,
                        driver_id,
                    },
                )
            })
            .collect();
        self.request_ids = self
            .requests
            .iter()
            .filter_map(|(k, r)| r.driver_id.clone().map(|d| (d, k.clone())))
            .collect();
    }
}
