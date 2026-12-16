//! Requests: answering, resolving and expiring them.

use ac_driver_api::protocol::DriverError;
use ac_protocol::events::{EventPayload, RequestResolvedData};
use ac_protocol::methods::RequestRespondResult;
use ac_protocol::model::{Request, RequestBody, RequestStatus, Resolution, ResolvedBy};
use ac_protocol::{ErrorObject, RequestId};
use ac_store::SessionBatch;
use tokio::time::Instant;

use super::Actor;
use super::link::timed;
use crate::error::driver_error;

/// Checks that a resolution fits the request it answers.
fn check_fit(request: &Request, resolution: &Resolution) -> Result<(), ErrorObject> {
    let bad = |m: &str| Err(ErrorObject::invalid_param("resolution", m));
    match (resolution, &request.body) {
        (Resolution::Declined(_), _) => Ok(()),
        (Resolution::Option(o), RequestBody::Permission(p)) => {
            if p.permission.options.iter().any(|x| x.id == o.option_id) {
                Ok(())
            } else {
                bad("the option is not one of the request's options")
            }
        }
        (Resolution::Option(_), _) => bad("an `option` resolution answers a permission request"),
        (Resolution::Answers(_), RequestBody::Question(_)) => Ok(()),
        (Resolution::Answers(_), _) => bad("an `answers` resolution answers a question request"),
        (Resolution::Unknown(_), _) => bad("unknown resolution type"),
    }
}

// CONTRACT: live_async is a turn-scoped question. It still needs the
// session's attention indicator, but the agent continues working.
pub(super) fn blocks_work(request: &Request) -> bool {
    !matches!(request.body, RequestBody::Question(_)) || request.liveness.as_str() != "live_async"
}

impl Actor {
    /// Removes an open request and adds its final state and
    /// `request.resolved` to a batch. Returns the closed request.
    pub(super) fn add_request_closed(
        &mut self,
        batch: &mut SessionBatch,
        rid: &RequestId,
        status: RequestStatus,
        resolution: Option<Resolution>,
        by: Option<ResolvedBy>,
    ) -> Option<Request> {
        let open = self.requests.remove(rid)?;
        if let Some(d) = &open.driver_id {
            self.request_ids.remove(d);
        }
        if blocks_work(&open.request)
            && !self.requests.values().any(|r| blocks_work(&r.request))
            && let Some(rt) = self.turn.as_mut()
            && let Some(since) = rt.waiting_since.take()
        {
            rt.waiting += Instant::now() - since;
        }
        let mut request = open.request;
        request.status = status;
        request.resolution = resolution;
        request.resolved_by = by;
        request.resolved_at = Some(self.shared.now());
        batch.put_request(request.clone());
        batch.append_event_at(
            self.shared.now(),
            EventPayload::RequestResolved(RequestResolvedData {
                request: request.clone(),
            }),
        );
        Some(request)
    }

    pub(super) async fn respond(
        &mut self,
        rid: RequestId,
        resolution: Resolution,
        by: ResolvedBy,
    ) -> Result<RequestRespondResult, ErrorObject> {
        let Some(open) = self.requests.get(&rid) else {
            let id = rid.clone();
            let stored = self
                .shared
                .db
                .rpc(move |s| async move { s.request(id).await })
                .await?;
            return match stored {
                Some(r) if r.session_id == self.sid => Err(ErrorObject::invalid_state(format!(
                    "the request is {}",
                    r.status
                ))),
                _ => Err(ErrorObject::not_found(rid.as_str())),
            };
        };
        check_fit(&open.request, &resolution)?;
        let Some(driver_id) = open.driver_id.clone() else {
            // The driver never gave it an id the server stored.
            let mut batch = self.batch();
            self.add_request_closed(&mut batch, &rid, RequestStatus::Expired, None, None);
            self.add_status(&mut batch);
            self.commit(batch).await?;
            return Err(ErrorObject::invalid_state(
                "the request can no longer be answered",
            ));
        };
        self.ensure_driver().await?;
        let timeout = self.timeout();
        let answered = match self.driver.as_mut() {
            Some(link) => {
                timed(
                    timeout,
                    link.session.resolve_request(&driver_id, resolution.clone()),
                )
                .await
            }
            None => Err(DriverError::Crashed {
                message: "no driver session".into(),
            }),
        };
        match answered {
            Ok(()) => {
                let mut batch = self.batch();
                let request = self.add_request_closed(
                    &mut batch,
                    &rid,
                    RequestStatus::Resolved,
                    Some(resolution),
                    Some(by),
                );
                self.add_status(&mut batch);
                self.commit(batch).await?;
                request
                    .map(|request| RequestRespondResult { request })
                    .ok_or_else(|| ErrorObject::internal("the request vanished"))
            }
            Err(DriverError::NotFound { .. }) => {
                let mut batch = self.batch();
                self.add_request_closed(&mut batch, &rid, RequestStatus::Expired, None, None);
                self.add_status(&mut batch);
                self.commit(batch).await?;
                Err(ErrorObject::invalid_state("the request is no longer open"))
            }
            Err(e) => {
                if matches!(e, DriverError::Crashed { .. }) {
                    self.on_fatal(e.clone()).await;
                }
                Err(driver_error(&e))
            }
        }
    }
}
