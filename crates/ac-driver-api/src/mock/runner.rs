//! Runs one mock turn: executes a script's steps through an
//! [`EventEmitter`].

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ac_protocol::driver::{DriverError, DriverItem, DriverRequest};
use ac_protocol::model::{
    AgentMessageItem, Capabilities, CostDetail, DeltaChannel, ItemBody, ItemStatus, ReasoningItem,
    RequestBody, Resolution, StopReason, Usage, UsageDetail,
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::script::Step;
use super::session::{Pending, Shared};
use crate::emit::{EmitError, EventEmitter};

/// Why a run of steps stopped early.
enum Stop {
    /// The turn was interrupted.
    Interrupted,
    /// The turn already ended (an `end`, `fail` or `fatal` step).
    Ended,
    /// The emitter refused an event.
    Emit(EmitError),
}

impl From<EmitError> for Stop {
    fn from(e: EmitError) -> Self {
        Stop::Emit(e)
    }
}

type StepResult = Result<(), Stop>;

/// Everything a turn needs.
pub(super) struct Runner {
    pub emitter: EventEmitter,
    pub shared: Arc<Mutex<Shared>>,
    pub cancel: CancellationToken,
    pub steer: mpsc::UnboundedReceiver<String>,
    pub turn_id: String,
    pub prompt: String,
    pub history: String,
    pub resolution: String,
}

impl Runner {
    /// Runs the steps and ends the turn. `Err` is a message to fail the turn
    /// with before any step runs.
    pub async fn run(mut self, steps: Result<Vec<Step>, String>) {
        let result = match steps {
            Ok(steps) => self.steps(&steps).await,
            Err(message) => Err(self.fail(message).await),
        };
        let outcome = match result {
            Ok(()) => self.end(StopReason::EndTurn, None).await,
            Err(Stop::Interrupted) => self.end(StopReason::Interrupted, None).await,
            Err(Stop::Ended) => Ok(()),
            Err(Stop::Emit(EmitError::Closed)) => Ok(()),
            Err(Stop::Emit(EmitError::Invalid(why))) => {
                let msg = format!("mock script emitted an invalid event: {why}");
                self.emitter
                    .turn_completed(StopReason::Error, None, Some(msg))
                    .await
            }
        };
        if let Err(e) = outcome {
            tracing::debug!(turn = %self.turn_id, error = %e, "mock turn could not end cleanly");
        }
        self.lock().pending.clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn caps(&self) -> Capabilities {
        self.lock().caps.clone()
    }

    async fn end(&self, reason: StopReason, usage: Option<Usage>) -> Result<(), EmitError> {
        let usage = usage.and_then(|u| trim_usage(u, &self.caps()));
        self.emitter.turn_completed(reason, usage, None).await
    }

    async fn fail(&self, message: String) -> Stop {
        match self
            .emitter
            .turn_completed(StopReason::Error, None, Some(message))
            .await
        {
            Ok(()) => Stop::Ended,
            Err(e) => Stop::Emit(e),
        }
    }

    /// The turn-local id `id`, made unique within the session.
    fn local(&self, id: &str) -> String {
        format!("{}/{id}", self.turn_id)
    }

    fn fill(&self, text: &str) -> String {
        text.replace("{prompt}", &self.prompt)
            .replace("{resolution}", &self.resolution)
            .replace("{history}", &self.history)
            .replace("{turn}", &self.turn_id)
    }

    /// Between steps: honour an interrupt, acknowledge steering.
    async fn checkpoint(&mut self) -> StepResult {
        if self.cancel.is_cancelled() {
            return Err(Stop::Interrupted);
        }
        while let Ok(text) = self.steer.try_recv() {
            self.ack_steer(&text).await?;
        }
        Ok(())
    }

    /// Steering is acknowledged with a one-shot agent message.
    async fn ack_steer(&self, text: &str) -> StepResult {
        let item = DriverItem {
            id: self.emitter.next_id("steer"),
            parent_id: None,
            status: ItemStatus::Completed,
            body: ItemBody::AgentMessage(AgentMessageItem {
                text: format!("Steered: {text}"),
            }),
        };
        Ok(self.emitter.item_completed(item).await?)
    }

    /// Waits `ms` (forever when `None`), acknowledging steering, until an
    /// interrupt.
    async fn wait(&mut self, ms: Option<u64>) -> StepResult {
        let deadline = ms.map(|ms| tokio::time::Instant::now() + Duration::from_millis(ms));
        loop {
            let sleep = async {
                match deadline {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => return Err(Stop::Interrupted),
                Some(text) = self.steer.recv() => self.ack_steer(&text).await?,
                () = sleep => return Ok(()),
            }
        }
    }

    async fn stream(
        &mut self,
        item_id: &str,
        channel: DeltaChannel,
        text: &str,
        chunk: Option<usize>,
        interval_ms: u64,
    ) -> StepResult {
        let chars: Vec<char> = text.chars().collect();
        let size = chunk.unwrap_or(chars.len()).max(1);
        for (i, part) in chars.chunks(size).enumerate() {
            if i > 0 && interval_ms > 0 {
                self.wait(Some(interval_ms)).await?;
            }
            self.checkpoint().await?;
            let part: String = part.iter().collect();
            self.emitter
                .item_delta(item_id, channel.clone(), &part)
                .await?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments, reason = "mirrors the step's fields")]
    async fn text_item(
        &mut self,
        body: ItemBody,
        text: &str,
        chunk: Option<usize>,
        interval_ms: u64,
        id: Option<&str>,
        parent_id: Option<&str>,
    ) -> StepResult {
        let id = match id {
            Some(id) => self.local(id),
            None => self.emitter.next_id("msg"),
        };
        let item = DriverItem {
            id: id.clone(),
            parent_id: parent_id.map(|p| self.local(p)),
            status: ItemStatus::InProgress,
            body,
        };
        self.emitter.item_started(item).await?;
        let text = self.fill(text);
        if !text.is_empty() {
            self.stream(&id, DeltaChannel::Text, &text, chunk, interval_ms)
                .await?;
        }
        Ok(self
            .emitter
            .complete_item(&id, ItemStatus::Completed)
            .await?)
    }

    fn steps<'a>(
        &'a mut self,
        steps: &'a [Step],
    ) -> Pin<Box<dyn Future<Output = StepResult> + Send + 'a>> {
        Box::pin(async move {
            for step in steps {
                self.checkpoint().await?;
                self.step(step).await?;
            }
            Ok(())
        })
    }

    async fn step(&mut self, step: &Step) -> StepResult {
        match step {
            Step::Emit { event } => self.emitter.send_raw(event.clone()).await?,
            Step::Message {
                text,
                chunk,
                interval_ms,
                id,
                parent_id,
            } => {
                let body = ItemBody::AgentMessage(AgentMessageItem {
                    text: String::new(),
                });
                let (id, parent) = (id.as_deref(), parent_id.as_deref());
                self.text_item(body, text, *chunk, *interval_ms, id, parent)
                    .await?;
            }
            Step::Reasoning {
                text,
                summarized,
                chunk,
                interval_ms,
                id,
                parent_id,
            } => {
                let body = ItemBody::Reasoning(ReasoningItem {
                    text: String::new(),
                    summarized: *summarized,
                });
                let (id, parent) = (id.as_deref(), parent_id.as_deref());
                self.text_item(body, text, *chunk, *interval_ms, id, parent)
                    .await?;
            }
            Step::Start { item } => {
                let mut item = item.clone();
                item.id = self.local(&item.id);
                item.parent_id = item.parent_id.map(|p| self.local(&p));
                self.emitter.item_started(item).await?;
            }
            Step::Stream {
                item_id,
                channel,
                text,
                chunk,
                interval_ms,
            } => {
                let (id, text) = (self.local(item_id), self.fill(text));
                self.stream(&id, channel.clone(), &text, *chunk, *interval_ms)
                    .await?;
            }
            Step::Update { item_id, patch } => {
                let id = self.local(item_id);
                self.emitter.item_updated(&id, patch.clone()).await?;
            }
            Step::Complete {
                item_id,
                status,
                body,
            } => {
                let id = self.local(item_id);
                let status = status.clone().unwrap_or(ItemStatus::Completed);
                match body {
                    None => self.emitter.complete_item(&id, status).await?,
                    Some(body) => {
                        let Some(mut item) = self.emitter.item(&id).await else {
                            return Err(EmitError::Invalid(format!(
                                "item `{id}` is not in progress"
                            ))
                            .into());
                        };
                        item.status = status;
                        item.body = body.clone();
                        self.emitter.item_completed(item).await?;
                    }
                }
            }
            Step::Request {
                request,
                on,
                otherwise,
            } => {
                let resolution = self.request(request.clone()).await?;
                let key = match &resolution {
                    Resolution::Option(o) => o.option_id.clone(),
                    Resolution::Answers(_) => "answers".to_owned(),
                    _ => "declined".to_owned(),
                };
                self.resolution = describe(&resolution);
                let branch = on.get(&key).unwrap_or(otherwise);
                self.steps(branch).await?;
            }
            Step::Sleep { ms } => self.wait(Some(*ms)).await?,
            Step::WaitForInterrupt => self.wait(None).await?,
            Step::Usage { usage } => {
                if let Some(u) = trim_usage(usage.clone(), &self.caps()) {
                    self.emitter.usage(u).await?;
                }
            }
            Step::RateLimit { info } => self.emitter.rate_limit(info.clone()).await?,
            Step::SessionTitle { title, usage } => {
                let usage = usage
                    .clone()
                    .and_then(|u| trim_title_usage(u, &self.caps()));
                self.emitter.session_title(self.fill(title), usage).await?;
            }
            Step::SetConfig {
                key,
                value,
                capabilities,
            } => {
                let config = {
                    let mut s = self.lock();
                    let ok = s.config.set(key, value.clone());
                    if ok && let Some(c) = capabilities {
                        s.caps = c.clone();
                    }
                    ok.then(|| s.config.clone())
                };
                let Some(config) = config else {
                    let msg = format!("config value for `{key}` has the wrong type");
                    return Err(self.fail(msg).await);
                };
                self.emitter
                    .config_changed(config, capabilities.clone())
                    .await?;
            }
            Step::End { stop_reason, usage } => {
                let reason = stop_reason.clone().unwrap_or(StopReason::EndTurn);
                self.end(reason, usage.clone()).await?;
                return Err(Stop::Ended);
            }
            Step::Fail { message } => return Err(self.fail(self.fill(message)).await),
            Step::Fatal { message } => {
                self.emitter
                    .fatal(DriverError::Crashed {
                        message: message.clone(),
                    })
                    .await?;
                return Err(Stop::Ended);
            }
        }
        Ok(())
    }

    /// Opens a request and waits for its resolution.
    async fn request(&mut self, mut request: DriverRequest) -> Result<Resolution, Stop> {
        request.id = self.local(&request.id);
        request.item_id = request.item_id.map(|i| self.local(&i));
        let options = match &request.body {
            RequestBody::Permission(p) => {
                Some(p.permission.options.iter().map(|o| o.id.clone()).collect())
            }
            _ => None,
        };
        let (tx, mut rx) = oneshot::channel();
        let id = request.id.clone();
        self.lock()
            .pending
            .insert(id.clone(), Pending { tx, options });
        self.emitter.request_opened(request).await?;
        loop {
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => {
                    self.lock().pending.remove(&id);
                    if self.emitter.is_request_open(&id).await {
                        self.emitter.request_withdrawn(&id).await?;
                    }
                    return Err(Stop::Interrupted);
                }
                r = &mut rx => {
                    return Ok(r.unwrap_or(Resolution::Declined(Default::default())));
                }
                Some(text) = self.steer.recv() => self.ack_steer(&text).await?,
            }
        }
    }
}

/// A short description of a resolution, for `{resolution}`.
fn describe(r: &Resolution) -> String {
    match r {
        Resolution::Option(o) => match &o.note {
            Some(n) => format!("{} ({n})", o.option_id),
            None => o.option_id.clone(),
        },
        Resolution::Answers(a) => a
            .answers
            .iter()
            .map(|(q, ans)| {
                let mut parts = ans.option_ids.clone();
                parts.extend(ans.text.clone());
                format!("{q}={}", parts.join("+"))
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => "declined".to_owned(),
    }
}

/// Trims usage to what the capabilities declare; `None` when nothing is
/// left.
/// A title's usage trimmed like any other, except that the one model that
/// made the title stays named when tokens are reported at all: the server
/// prices the title's row by it, whatever the `usage` capability says.
fn trim_title_usage(u: Usage, caps: &Capabilities) -> Option<Usage> {
    let named = match u.models.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    };
    let mut out = trim_usage(u, caps)?;
    if out.models.is_empty()
        && out.tokens.is_some()
        && let Some(mut model) = named
    {
        if caps.cost == CostDetail::None {
            model.cost = None;
        }
        out.models.push(model);
    }
    Some(out)
}

pub(super) fn trim_usage(mut u: Usage, caps: &Capabilities) -> Option<Usage> {
    match caps.usage {
        UsageDetail::None => {
            u.tokens = None;
            u.context = None;
            u.models.clear();
        }
        UsageDetail::ContextOnly => {
            u.tokens = None;
            u.models.clear();
        }
        UsageDetail::PerTurn => u.models.clear(),
        _ => {}
    }
    if caps.cost == CostDetail::None {
        u.cost = None;
        for m in &mut u.models {
            m.cost = None;
        }
    }
    u.duration_ms = None;
    u.changes = None;
    (u != Usage::default()).then_some(u)
}
