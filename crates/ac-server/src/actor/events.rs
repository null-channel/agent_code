//! Driver events other than items: turn lifecycle, requests, usage, rate
//! limits, configuration, and the driver dying. (The session's title is in
//! [`super::naming`].)

use ac_driver_api::protocol::{DriverError, DriverEvent, DriverRequest, ReadyEvent};
use ac_protocol::events::{
    Event, EventPayload, RateLimitUpdatedData, RequestOpenedData, UsageUpdatedData,
};
use ac_protocol::model::{
    Durations, Liveness, Request, RequestStatus, SessionPatch, StopReason, Usage,
};
use ac_protocol::{DriverKind, RequestId};
use tokio::time::Instant;

use super::{Actor, OpenRequest};
use crate::server::memory;

impl Actor {
    pub(super) fn driver_kind(&self) -> DriverKind {
        self.agent
            .as_ref()
            .map_or_else(|| DriverKind::from("unknown"), |a| a.def.driver.clone())
    }

    /// How the agent bills, as its last probe said.
    pub(super) fn billing(&self) -> Option<ac_protocol::model::Billing> {
        self.agent.as_ref().and_then(|a| a.billing())
    }

    /// Handles one event from the driver session.
    pub(super) async fn on_driver_event(&mut self, e: DriverEvent) {
        let item_event = matches!(
            e,
            DriverEvent::ItemStarted(_)
                | DriverEvent::ItemDelta(_)
                | DriverEvent::ItemUpdated(_)
                | DriverEvent::ItemCompleted(_)
        );
        if item_event && self.item_turn().is_none() {
            // No turn to attach it to yet: hold it until the next one.
            if self.held.len() < self.shared.config.limits.held_events {
                self.held.push(e);
            } else {
                tracing::warn!(session = %self.sid, "too many item events with no turn; dropped");
            }
            return;
        }
        match e {
            DriverEvent::Ready(r) => self.on_ready(r).await,
            DriverEvent::TurnStarted(t) => {
                if let Some(rt) = self.turn.as_mut() {
                    rt.driver_turn = Some(t.turn_id.clone());
                    let tid = rt.turn.id.clone();
                    self.driver_turns.insert(tid.clone(), t.turn_id.clone());
                    let mut batch = self.batch();
                    batch.set_driver_turn_id(tid, Some(t.turn_id));
                    self.commit_logged(batch).await;
                }
            }
            DriverEvent::ItemStarted(i) => {
                if let Some(t) = self.item_turn() {
                    self.on_item_started(i.item, t).await;
                }
            }
            DriverEvent::ItemDelta(d) => self.on_item_delta(d),
            DriverEvent::ItemUpdated(u) => self.on_item_updated(u),
            DriverEvent::ItemCompleted(i) => {
                if let Some(t) = self.item_turn() {
                    self.on_item_completed(i.item, t).await;
                }
            }
            DriverEvent::RequestOpened(r) => self.on_request_opened(r.request).await,
            DriverEvent::RequestWithdrawn(w) => {
                if let Some(rid) = self.request_ids.get(&w.request_id).cloned() {
                    let mut batch = self.batch();
                    self.add_request_closed(&mut batch, &rid, RequestStatus::Expired, None, None);
                    self.add_status(&mut batch);
                    self.commit_logged(batch).await;
                }
            }
            DriverEvent::Usage(u) => self.on_usage(u.usage),
            DriverEvent::RateLimit(r) => {
                let mut batch = self.batch();
                batch.set_rate_limit(Some(r.info.clone()));
                self.commit_logged(batch).await;
                let ts = self.shared.now();
                memory::lock(&self.notes).record_limit(ts, r.info.clone());
                self.publish(&Event::ephemeral(
                    self.sid.clone(),
                    ts,
                    EventPayload::RateLimitUpdated(RateLimitUpdatedData { info: r.info }),
                ));
            }
            DriverEvent::ConfigChanged(c) => {
                let mut batch = self.batch();
                let config = self.keep_server_settings(c.config);
                self.add_patch(
                    &mut batch,
                    SessionPatch {
                        config: Some(config),
                        capabilities: c.capabilities,
                        ..SessionPatch::default()
                    },
                );
                self.commit_logged(batch).await;
            }
            DriverEvent::TurnCompleted(t) => {
                if let Some(rt) = &self.turn
                    && rt.driver_turn.as_ref().is_some_and(|d| *d != t.turn_id)
                {
                    tracing::warn!(session = %self.sid, "turn_completed for another turn id");
                }
                self.finish_turn(t.stop_reason, t.usage, t.error, false)
                    .await;
            }
            DriverEvent::SessionTitle(t) => self.on_session_title(t).await,
            DriverEvent::Fatal(f) => self.on_fatal(f.error).await,
            DriverEvent::Unknown(u) => {
                tracing::debug!(event = %u.tag, "unknown driver event; ignored");
            }
        }
    }

    async fn on_ready(&mut self, r: ReadyEvent) {
        let mut batch = self.batch();
        batch.set_resume_token(r.resume_token);
        let config = self.keep_server_settings(r.config);
        if config != self.session.config || r.capabilities.is_some() {
            self.add_patch(
                &mut batch,
                SessionPatch {
                    config: Some(config),
                    capabilities: r.capabilities,
                    ..SessionPatch::default()
                },
            );
        }
        self.commit_logged(batch).await;
    }

    fn on_usage(&mut self, usage: Usage) {
        let model = self
            .turn
            .as_ref()
            .and_then(|t| t.turn.model.clone())
            .or_else(|| self.session.config.model.clone());
        let billing = self.billing();
        let Some(rt) = self.turn.as_mut() else {
            return;
        };
        rt.usage = Some(usage.clone());
        let usage = self
            .shared
            .services
            .usage
            .live_usage(usage, model.as_deref(), billing);
        let now = Instant::now();
        let total = (now - rt.started).as_millis() as u64;
        let mut waiting = rt.waiting;
        if let Some(since) = rt.waiting_since {
            waiting += now - since;
        }
        let waiting = (waiting.as_millis() as u64).min(total);
        let mut live = usage;
        live.duration_ms = Some(Durations {
            total,
            working: total - waiting,
            waiting,
        });
        live.tool_calls = Some(rt.tool_calls);
        let turn_id = rt.turn.id.clone();
        self.publish_ephemeral(EventPayload::UsageUpdated(UsageUpdatedData {
            turn_id,
            usage: live,
        }));
    }

    async fn on_request_opened(&mut self, d: DriverRequest) {
        if self.request_ids.contains_key(&d.id) {
            tracing::warn!(session = %self.sid, request = %d.id, "driver reopened a request; ignored");
            return;
        }
        let id = RequestId::generate();
        self.request_ids.insert(d.id.clone(), id.clone());
        let mut body = d.body;
        let access = self.access_prompt(&mut body);
        crate::fit::fit_request_body(&mut body, self.shared.config.limits.request_bytes);
        let request = Request {
            id: id.clone(),
            session_id: self.sid.clone(),
            turn_id: self.turn.as_ref().map(|t| t.turn.id.clone()),
            item_id: d.item_id.and_then(|i| self.item_ids.get(&i).cloned()),
            liveness: d.liveness,
            status: RequestStatus::Open,
            body,
            resolution: None,
            resolved_by: None,
            created_at: self.shared.now(),
            resolved_at: None,
        };
        if super::requests::blocks_work(&request)
            && let Some(rt) = self.turn.as_mut()
            && rt.waiting_since.is_none()
        {
            rt.waiting_since = Some(Instant::now());
        }
        self.requests.insert(
            id.clone(),
            OpenRequest {
                request: request.clone(),
                access,
                driver_id: Some(d.id.clone()),
            },
        );
        let mut batch = self.batch();
        batch.put_request(request.clone());
        batch.set_driver_request_id(id, Some(d.id));
        // The status change to `waiting` comes first, in the same batch: a
        // client never holds an open request while it still shows the
        // session `running`. (Closing a request is the other way round:
        // `request.resolved`, then the status.)
        self.add_status(&mut batch);
        batch.append_event_at(
            self.shared.now(),
            EventPayload::RequestOpened(RequestOpenedData { request }),
        );
        self.commit_logged(batch).await;
    }

    /// The driver session died: expire live requests, fail the turn, mark
    /// the session, and drop the driver. The next use reopens it (resuming
    /// with the stored token when the driver declares `resume`).
    pub(super) async fn on_fatal(&mut self, error: DriverError) {
        let mut message = error.to_string();
        crate::fit::shorten(&mut message, self.shared.config.limits.error_bytes);
        let expired = matches!(&error, DriverError::Other { code, .. } if code == "sandbox_access_expired")
            && self.access_store().is_some();
        if !expired {
            tracing::warn!(session = %self.sid, error = %message, "driver session died");
            self.shared
                .services
                .observer
                .driver_crash(&self.driver_kind());
        }
        if let Some(link) = self.driver.take() {
            link.close(self.timeout()).await;
        }
        self.item_ids.clear();
        // A planned expiry ends the worker, not the session. A running
        // turn still records the interruption, while an idle session stays idle.
        self.error = (!expired).then(|| message.clone());
        let mut batch = self.batch();
        // Items in progress outside the running turn (emitted after a turn
        // ended) end here; the running turn's are ended with the turn.
        let running = self.turn.as_ref().map(|t| t.turn.id.clone());
        let orphans: Vec<String> = self
            .items
            .iter()
            .filter(|(_, i)| running.as_ref() != Some(&i.turn_id))
            .map(|(k, _)| k.clone())
            .collect();
        let now = self.shared.now();
        for key in orphans {
            if let Some(mut item) = self.items.remove(&key) {
                item.status = ac_protocol::model::ItemStatus::Cancelled;
                item.completed_at = Some(now);
                crate::fit::fit_body(&mut item.body, self.fit_limits());
                self.add_item_completed(&mut batch, &item);
            }
        }
        self.held.clear();
        let live: Vec<RequestId> = self
            .requests
            .iter()
            .filter(|(_, r)| r.request.liveness != Liveness::Resumable)
            .map(|(k, _)| k.clone())
            .collect();
        for rid in live {
            self.add_request_closed(&mut batch, &rid, RequestStatus::Expired, None, None);
        }
        if self.turn.is_some() {
            self.commit_logged(batch).await;
            self.finish_turn(StopReason::Error, None, Some(message), true)
                .await;
        } else {
            self.add_status(&mut batch);
            self.commit_logged(batch).await;
        }
        self.request_ids
            .retain(|_, rid| self.requests.contains_key(rid));
    }

    /// The driver dropped its event channel without `fatal`.
    pub(super) async fn on_driver_gone(&mut self) {
        if self.turn.is_some() || !self.requests.is_empty() || !self.items.is_empty() {
            self.on_fatal(DriverError::Crashed {
                message: "the driver session ended unexpectedly".into(),
            })
            .await;
        } else if let Some(link) = self.driver.take() {
            link.close(self.timeout()).await;
        }
    }
}
