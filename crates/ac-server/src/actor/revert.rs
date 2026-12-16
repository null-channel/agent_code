//! `workspace/revert` with the rewind rules of agents.md section 10.
//!
//! | Driver's `rewind` | Revert does |
//! |---|---|
//! | `conversation_and_files` | the driver rewinds both; the server restores files from its checkpoint to verify |
//! | `conversation` | the driver rewinds the conversation; the server restores files |
//! | `none` | refused unless `files_only`; then the server restores files and the agent gets a `files_reverted` notice at the start of the next turn |
//!
//! Rewound turns are kept with `rewound_at` set and announced with
//! `turns.rewound`; turn indexes are never reused.

use ac_driver_api::protocol::DriverError;
use ac_protocol::events::{EventPayload, TurnsRewoundData};
use ac_protocol::methods::{WorkspaceRevertParams, WorkspaceRevertResult};
use ac_protocol::model::{NoticeCode, NoticeItem, NoticeLevel, Rewind, Turn};
use ac_protocol::{ErrorObject, TurnId};

use super::Actor;
use super::link::timed;
use crate::error::driver_error;
use crate::server::memory;
use crate::services::workspace::CHECKPOINTS;

impl Actor {
    pub(super) async fn session_turn(&mut self, id: &TurnId) -> Result<Turn, ErrorObject> {
        let tid = id.clone();
        self.shared
            .db
            .rpc(move |s| async move { s.turn(tid).await })
            .await?
            .filter(|t| t.session_id == self.sid)
            .ok_or_else(|| ErrorObject::not_found(id.as_str()))
    }

    pub(super) async fn revert(
        &mut self,
        p: WorkspaceRevertParams,
    ) -> Result<WorkspaceRevertResult, ErrorObject> {
        crate::questions::require_workspace(&self.project.id)?;
        if self.turn.is_some() {
            return Err(ErrorObject::conflict("a turn is running"));
        }
        let turn = self.session_turn(&p.to_turn).await?;
        let Some(before) = turn.checkpoint.as_ref().and_then(|c| c.before.clone()) else {
            return Err(ErrorObject::unsupported(CHECKPOINTS));
        };
        let files_only = p.files_only || p.paths.is_some();
        let rewind = self.session.capabilities.rewind.clone();
        let ctx = self.ctx();
        let ws = self.shared.services.workspace.clone();
        let kind = self.driver_kind();
        if files_only {
            let files = ws
                .revert(&ctx, &before, p.paths.as_deref())
                .await
                .map_err(|e| e.to_error_object())?;
            let text = if files.is_empty() {
                format!(
                    "Files were restored to their state before turn {}; nothing had changed.",
                    turn.index
                )
            } else {
                format!(
                    "Files were restored to their state before turn {}: {}.",
                    turn.index,
                    files.join(", ")
                )
            };
            memory::lock(&self.notes).pending_notices.push(NoticeItem {
                level: NoticeLevel::Info,
                code: NoticeCode::FilesReverted,
                text,
            });
            self.shared.services.observer.revert(&kind, false);
            return Ok(WorkspaceRevertResult {
                files,
                conversation_rewound: false,
                rewound_turn_ids: Vec::new(),
            });
        }
        if rewind == Rewind::None || !rewind.is_known() {
            return Err(ErrorObject::unsupported("rewind"));
        }
        if turn.is_rewound() {
            return Err(ErrorObject::invalid_state("that turn was already rewound"));
        }
        let Some(driver_turn) = self.driver_turns.get(&turn.id).cloned() else {
            return Err(ErrorObject::invalid_state(
                "the agent never named that turn, so it cannot be rewound",
            ));
        };
        // A rewind may restart the harness: with the project's trust as it
        // is now, never as it was when the driver session opened.
        self.driver_follows_trust("rewind the conversation").await?;
        self.ensure_driver().await?;
        // The files the revert is about to change, named before the driver
        // touches them (a driver that rewinds files changes them itself).
        let changed: Vec<String> = match ws.diff(&ctx, &before, None, None).await {
            Ok(d) => d.into_iter().map(|f| f.path).collect(),
            Err(_) => Vec::new(),
        };
        let timeout = self.timeout();
        let rewound = match self.driver.as_mut() {
            Some(l) => timed(timeout, l.session.rewind(&driver_turn)).await,
            None => Err(DriverError::Crashed {
                message: "no driver session".into(),
            }),
        };
        if let Err(e) = rewound {
            if matches!(e, DriverError::Crashed { .. }) {
                self.on_fatal(e.clone()).await;
            }
            return Err(driver_error(&e));
        }
        // With `conversation` the server restores files. With
        // `conversation_and_files` the driver did, and the server checks
        // the result against its own checkpoint, restoring from it only
        // when they differ.
        let restored = if rewind == Rewind::ConversationAndFiles
            && ws.matches_checkpoint(&ctx, &before).await.unwrap_or(false)
        {
            Ok(changed)
        } else {
            ws.revert(&ctx, &before, None).await.map(|mut files| {
                for f in changed {
                    if !files.contains(&f) {
                        files.push(f);
                    }
                }
                files.sort();
                files
            })
        };
        let sid = self.sid.clone();
        let all = self
            .shared
            .db
            .rpc(move |s| async move { s.session_turns(sid).await })
            .await?;
        let ids: Vec<TurnId> = all
            .iter()
            .filter(|t| t.index >= turn.index && !t.is_rewound())
            .map(|t| t.id.clone())
            .collect();
        let now = self.shared.now();
        let mut batch = self.batch();
        batch.mark_turns_rewound(ids.clone(), now);
        batch.append_event_at(
            self.shared.now(),
            EventPayload::TurnsRewound(TurnsRewoundData {
                turn_ids: ids.clone(),
                rewound_at: now,
            }),
        );
        self.commit(batch).await?;
        self.last_turn = all
            .iter()
            .rev()
            .find(|t| t.index < turn.index && !t.is_rewound())
            .map(|t| t.id.clone());
        self.shared.services.observer.revert(&kind, true);
        let files = restored.map_err(|e| e.to_error_object())?;
        Ok(WorkspaceRevertResult {
            files,
            conversation_rewound: true,
            rewound_turn_ids: ids,
        })
    }
}
