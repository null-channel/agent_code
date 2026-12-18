//! Turns: start, steer, interrupt and the end of a turn.

use std::time::Duration;

use ac_driver_api::protocol::DriverError;
use ac_protocol::events::{
    CheckpointCreatedData, EventPayload, TurnCompletedData, TurnStartedData,
};
use ac_protocol::methods::{TurnInterruptResult, TurnStartResult, TurnSteerResult, UsagePurpose};
use ac_protocol::model::{
    CheckpointPosition, ContentBlock, Item, ItemBody, ItemStatus, NoticeCode, RequestStatus,
    SessionPatch, StopReason, Turn, TurnCheckpoint, TurnStatus, Usage, UserMessageItem,
};
use ac_protocol::{ErrorObject, ItemId, Timestamp, TurnId};
use ac_store::UsageTotals;
use ac_usage::{Measured, RowContext, Timing, TurnUsageInput};
use tokio::time::Instant;

use super::link::timed;
use super::{Actor, RunningTurn};
use crate::error::driver_error;
use crate::server::memory;

/// Checks client input: images need `data` and the `images` capability.
pub(super) fn check_input(input: &[ContentBlock], images: bool) -> Result<(), ErrorObject> {
    for block in input {
        if let ContentBlock::Image(img) = block {
            if img.data.is_none() {
                return Err(ErrorObject::invalid_param(
                    "input",
                    "an image block must include `data`",
                ));
            }
            if !images {
                return Err(ErrorObject::unsupported("images"));
            }
        }
    }
    Ok(())
}

/// The user's blocks as stored: image sizes filled in.
fn stored_input(input: &[ContentBlock]) -> Vec<ContentBlock> {
    let mut out = input.to_vec();
    for block in &mut out {
        if let ContentBlock::Image(img) = block
            && img.size.is_none()
            && let Some(data) = &img.data
        {
            let pad = data.bytes().rev().take_while(|b| *b == b'=').count();
            img.size = Some((data.len() / 4 * 3).saturating_sub(pad) as u64);
        }
    }
    out
}

fn turn_status(stop: &StopReason) -> TurnStatus {
    match stop {
        StopReason::Interrupted => TurnStatus::Interrupted,
        StopReason::Error => TurnStatus::Failed,
        _ => TurnStatus::Completed,
    }
}

impl Actor {
    /// A completed `user_message` item in a turn.
    fn user_item(&self, turn_id: &TurnId, input: &[ContentBlock]) -> Item {
        let now = self.shared.now();
        Item {
            id: ItemId::generate(),
            turn_id: turn_id.clone(),
            parent_id: None,
            status: ItemStatus::Completed,
            created_at: now,
            completed_at: Some(now),
            body: ItemBody::UserMessage(UserMessageItem {
                content: stored_input(input),
            }),
        }
    }

    pub(super) async fn start_turn(
        &mut self,
        input: Vec<ContentBlock>,
    ) -> Result<TurnStartResult, ErrorObject> {
        crate::questions::check_input(&self.project.id, &input)?;
        if self.turn.is_some() {
            return Err(ErrorObject::conflict("a turn is already running"));
        }
        if input.is_empty() {
            return Err(ErrorObject::invalid_param("input", "the prompt is empty"));
        }
        check_input(&input, self.session.capabilities.images)?;
        self.check_trust(true).await?;
        self.ensure_driver().await?;
        check_input(&input, self.session.capabilities.images)?;
        let turn_id = TurnId::generate();
        let ctx = self.ctx();
        let before = if crate::questions::is_questions(&self.project.id) {
            None
        } else {
            let ws = &self.shared.services.workspace;
            match crate::probes::profile_future!(
                crate::profile::CHECKPOINT_BEFORE,
                ws.checkpoint(&ctx, &turn_id, CheckpointPosition::Before)
            ) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!(error = %e, "checkpoint before the turn failed");
                    None
                }
            }
        };
        let notices = std::mem::take(&mut memory::lock(&self.notes).pending_notices);
        let mut driver_input: Vec<ContentBlock> = notices
            .iter()
            .filter(|n| n.code == NoticeCode::FilesReverted)
            .map(|n| ContentBlock::text(format!("[agentcode notice] {}", n.text)))
            .collect();
        driver_input.extend(input.iter().cloned());
        // Taken before the harness can act on the turn.
        let (config, config_notice) = self.watch_config().await;
        let timeout = self.timeout();
        let started = match self.driver.as_mut() {
            Some(link) => timed(timeout, link.session.start_turn(driver_input)).await,
            None => Err(DriverError::Crashed {
                message: "no driver session".into(),
            }),
        };
        if let Err(e) = started {
            memory::lock(&self.notes).pending_notices = notices;
            drop(config);
            self.forget_turn_digest().await;
            if matches!(e, DriverError::Crashed { .. }) {
                self.on_fatal(e.clone()).await;
            }
            return Err(driver_error(&e));
        }
        let now = self.shared.now();
        let turn = Turn {
            id: turn_id.clone(),
            session_id: self.sid.clone(),
            index: self.next_index,
            status: TurnStatus::Running,
            stop_reason: None,
            model: self.session.config.model.clone(),
            started_at: now,
            completed_at: None,
            usage: Usage::default(),
            checkpoint: before.as_ref().map(|b| TurnCheckpoint {
                before: Some(b.clone()),
                after: None,
            }),
            error: None,
            rewound_at: None,
        };
        self.next_index += 1;
        self.error = None;
        self.turn = Some(RunningTurn {
            turn: turn.clone(),
            driver_turn: None,
            started: Instant::now(),
            waiting_since: None,
            waiting: Duration::ZERO,
            tool_calls: 0,
            usage: None,
            config,
        });
        self.last_turn = Some(turn_id.clone());
        let mut batch = self.batch();
        batch.put_turn(turn.clone());
        batch.append_event_at(
            self.shared.now(),
            EventPayload::TurnStarted(TurnStartedData { turn }),
        );
        let user = self.user_item(&turn_id, &input);
        self.add_item_started(&mut batch, &user);
        self.add_item_completed(&mut batch, &user);
        for notice in notices.into_iter().chain(config_notice) {
            let now = self.shared.now();
            let item = Item {
                id: ItemId::generate(),
                turn_id: turn_id.clone(),
                parent_id: None,
                status: ItemStatus::Completed,
                created_at: now,
                completed_at: Some(now),
                body: ItemBody::Notice(notice),
            };
            self.add_item_started(&mut batch, &item);
            self.add_item_completed(&mut batch, &item);
        }
        if let Some(b) = before {
            batch.append_event_at(
                self.shared.now(),
                EventPayload::CheckpointCreated(CheckpointCreatedData {
                    turn_id: turn_id.clone(),
                    position: CheckpointPosition::Before,
                    checkpoint: b,
                }),
            );
        }
        // A session without a title takes one from this prompt, in the
        // same `session.updated` as the status.
        let title = self.provisional_for(&input);
        self.add_status_with(
            &mut batch,
            SessionPatch {
                title: title.clone(),
                // Continuing an archived conversation puts it back in active lists.
                archived: self.session.archived.then_some(false),
                ..SessionPatch::default()
            },
        );
        self.commit(batch).await?;
        self.provisional_committed(title);
        // Items a driver emitted while no turn existed belong to this one.
        for e in std::mem::take(&mut self.held) {
            self.on_driver_event(e).await;
        }
        Ok(TurnStartResult { turn_id })
    }

    pub(super) async fn steer(
        &mut self,
        input: Vec<ContentBlock>,
    ) -> Result<TurnSteerResult, ErrorObject> {
        crate::questions::check_input(&self.project.id, &input)?;
        if !self.session.capabilities.steer {
            return Err(ErrorObject::unsupported("steer"));
        }
        let Some(turn_id) = self.turn.as_ref().map(|t| t.turn.id.clone()) else {
            return Err(ErrorObject::invalid_state("no turn is running"));
        };
        if input.is_empty() {
            return Err(ErrorObject::invalid_param("input", "the input is empty"));
        }
        check_input(&input, self.session.capabilities.images)?;
        let timeout = self.timeout();
        let steered = match self.driver.as_mut() {
            Some(link) => timed(timeout, link.session.steer(input.clone())).await,
            None => Err(DriverError::Crashed {
                message: "no driver session".into(),
            }),
        };
        if let Err(e) = steered {
            if matches!(e, DriverError::Crashed { .. }) {
                self.on_fatal(e.clone()).await;
            }
            return Err(driver_error(&e));
        }
        let user = self.user_item(&turn_id, &input);
        let mut batch = self.batch();
        self.add_item_started(&mut batch, &user);
        self.add_item_completed(&mut batch, &user);
        self.commit(batch).await?;
        Ok(TurnSteerResult { turn_id })
    }

    pub(super) async fn interrupt(&mut self) -> Result<TurnInterruptResult, ErrorObject> {
        let Some(turn_id) = self.turn.as_ref().map(|t| t.turn.id.clone()) else {
            return Ok(TurnInterruptResult { turn_id: None });
        };
        let timeout = self.timeout();
        let r = match self.driver.as_mut() {
            Some(link) => timed(timeout, link.session.interrupt()).await,
            None => Err(DriverError::Crashed {
                message: "no driver session".into(),
            }),
        };
        if let Err(e) = r {
            tracing::warn!(error = %e, "interrupt failed; ending the turn here");
            if matches!(e, DriverError::Crashed { .. }) {
                self.on_fatal(e).await;
            } else {
                // The driver may still be running the turn: close its
                // session, so no new turn starts on top of it; the next use
                // opens (resumes) a fresh one. What it already sent (a turn
                // completion with its usage, say) is applied first.
                if let Some(link) = self.driver.take() {
                    let sent = link
                        .close_draining(self.timeout(), super::link::DRAIN_GRACE)
                        .await;
                    for e in sent {
                        if self.turn.is_none() {
                            break;
                        }
                        self.on_driver_event(e).await;
                    }
                }
                self.item_ids.clear();
                self.finish_turn(StopReason::Interrupted, None, None, false)
                    .await;
            }
        }
        Ok(TurnInterruptResult {
            turn_id: Some(turn_id),
        })
    }

    /// Ends the running turn: completes stragglers, expires its requests,
    /// takes the after checkpoint, writes the usage row and publishes
    /// `turn.completed`, all in one batch. `keep_resumable` leaves resumable
    /// requests open (the driver died but may come back).
    pub(super) async fn finish_turn(
        &mut self,
        stop: StopReason,
        usage: Option<Usage>,
        error: Option<String>,
        keep_resumable: bool,
    ) {
        let Some(mut rt) = self.turn.take() else {
            return;
        };
        let end = Instant::now();
        let config_notice = self.settle_config(rt.config.take()).await;
        let now = self.shared.now();
        let mut batch = self.batch();
        if let Some(notice) = config_notice {
            let item = Item {
                id: ItemId::generate(),
                turn_id: rt.turn.id.clone(),
                parent_id: None,
                status: ItemStatus::Completed,
                created_at: now,
                completed_at: Some(now),
                body: ItemBody::Notice(notice),
            };
            self.add_item_started(&mut batch, &item);
            self.add_item_completed(&mut batch, &item);
        }
        // Items the driver left open.
        let open: Vec<String> = self
            .items
            .iter()
            .filter(|(_, i)| i.turn_id == rt.turn.id)
            .map(|(k, _)| k.clone())
            .collect();
        for key in open {
            if let Some(mut item) = self.items.remove(&key) {
                item.status = ItemStatus::Cancelled;
                item.completed_at = Some(now);
                crate::fit::fit_body(&mut item.body, self.fit_limits());
                self.add_item_completed(&mut batch, &item);
            }
        }
        // Requests of this turn that are still open.
        let expire: Vec<_> = self
            .requests
            .iter()
            .filter(|(_, r)| r.request.turn_id.as_ref() == Some(&rt.turn.id))
            .filter(|(_, r)| {
                !keep_resumable || r.request.liveness != ac_protocol::model::Liveness::Resumable
            })
            .map(|(k, _)| k.clone())
            .collect();
        for rid in expire {
            self.add_request_closed(&mut batch, &rid, RequestStatus::Expired, None, None);
        }
        if let Some(since) = rt.waiting_since.take() {
            rt.waiting += end - since;
        }
        let ctx = self.ctx();
        let ws = self.shared.services.workspace.clone();
        let before = rt.turn.checkpoint.as_ref().and_then(|c| c.before.clone());
        let mut after = None;
        let mut changes = None;
        if let Some(b) = &before {
            match crate::probes::profile_future!(
                crate::profile::CHECKPOINT_AFTER,
                ws.checkpoint(&ctx, &rt.turn.id, CheckpointPosition::After)
            ) {
                Ok(Some(a)) => {
                    changes = crate::probes::profile_future!(
                        crate::profile::CHECKPOINT_CHANGES,
                        ws.changes(&ctx, b, &a)
                    )
                    .ok();
                    after = Some(a);
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "checkpoint after the turn failed"),
            }
        }
        let total = (end - rt.started).as_millis() as u64;
        let waiting = (rt.waiting.as_millis() as u64).min(total);
        let model = rt.turn.model.clone().or(self.session.config.model.clone());
        let row = self.shared.services.usage.finalize_turn(TurnUsageInput {
            context: RowContext {
                turn_id: Some(rt.turn.id.clone()),
                session_id: self.sid.clone(),
                project_id: self.session.project_id.clone(),
                agent_id: self.session.agent_id.clone(),
                driver: self.driver_kind(),
                purpose: UsagePurpose::Turn,
                started_at: rt.turn.started_at,
            },
            model,
            billing: self.billing(),
            reported: usage.or(rt.usage.take()),
            measured: Measured {
                timing: Some(Timing {
                    total_ms: total,
                    waiting_ms: waiting,
                }),
                tool_calls: Some(rt.tool_calls),
                changes,
            },
        });
        let u = row.usage.clone();
        let error = error.map(|mut e| {
            crate::fit::shorten(&mut e, self.shared.config.limits.error_bytes);
            e
        });
        let mut turn = rt.turn;
        let status = turn_status(&stop);
        turn.status = status.clone();
        turn.stop_reason = Some(stop);
        turn.completed_at = Some(now);
        turn.usage = u.clone();
        turn.error = error;
        if let Some(a) = &after {
            turn.checkpoint = Some(TurnCheckpoint {
                before: before.clone(),
                after: Some(a.clone()),
            });
            batch.append_event_at(
                self.shared.now(),
                EventPayload::CheckpointCreated(CheckpointCreatedData {
                    turn_id: turn.id.clone(),
                    position: CheckpointPosition::After,
                    checkpoint: a.clone(),
                }),
            );
        }
        batch.put_turn(turn.clone());
        batch.append_event_at(
            self.shared.now(),
            EventPayload::TurnCompleted(TurnCompletedData { turn: turn.clone() }),
        );
        batch.insert_usage(row);
        let mut totals = UsageTotals::new();
        if let Some(epoch) = Timestamp::from_unix_millis(0) {
            totals.add(&self.session.usage, epoch);
        }
        totals.add(&u, turn.started_at);
        let status_now = self.desired_status();
        let error = (status_now == ac_protocol::model::SessionStatus::Error)
            .then(|| self.error.clone())
            .flatten();
        self.add_patch(
            &mut batch,
            SessionPatch {
                usage: Some(totals.total()),
                status: (status_now != self.session.status).then_some(status_now),
                error,
                ..SessionPatch::default()
            },
        );
        self.commit_logged(batch).await;
        let kind = self.driver_kind();
        self.shared.services.observer.turn_finished(&kind, &status);
        if self.restart_pending
            && self.driver.is_some()
            && let Err(e) = self.reopen_driver().await
        {
            tracing::warn!(error = %e, "reopening the driver after a config change failed");
        }
        // `auto_push`: after a turn that completed, not one that was
        // interrupted or failed.
        if status == TurnStatus::Completed {
            self.auto_push().await;
        }
    }
}
