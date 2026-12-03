//! A driver wrapping the mock with hooks for failure cases the mock does
//! not script: a failing interrupt, resumable requests answered after a
//! restart, a stalled call, items sent before any turn.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ac_driver_api::protocol::{
    DriverError, DriverEvent, DriverProbeParams, ItemStartedEvent, OpenParams, ProbeReport,
    ResumeToken, TurnCompletedEvent,
};
use ac_driver_api::{Driver, DriverHost, DriverSession, EventSender, MockDriver};
use ac_protocol::driver::{DriverDescriptor, DriverItem};
use ac_protocol::model::{
    AgentMessageItem, Capabilities, ConfigEffect, ConfigValue, ContentBlock, ItemBody, ItemStatus,
    Liveness, Resolution, StopReason, Usage,
};
use async_trait::async_trait;
use tokio::sync::{Notify, mpsc};

/// What the wrapper does differently from the mock.
#[derive(Default)]
pub struct Hooks {
    pub opens: AtomicUsize,
    pub closes: AtomicUsize,
    /// `interrupt` fails with this (and does not stop the turn).
    pub interrupt_error: Mutex<Option<DriverError>>,
    /// Before failing (with `interrupt_error`), `interrupt` sends a turn
    /// completion carrying this usage, as a harness that finished the turn
    /// just as the interrupt went wrong would.
    pub complete_before_failing: Mutex<Option<Usage>>,
    /// Requests the mock opens are made `resumable`.
    pub resumable: AtomicBool,
    /// `resolve_request` records the id and succeeds without the mock.
    pub accept_resolutions: AtomicBool,
    pub resolved: Mutex<Vec<String>>,
    /// `set_config` signals `entered`, then waits for `release`.
    pub stall_set_config: AtomicBool,
    pub entered: Notify,
    pub release: Notify,
    /// Item events sent right after `ready`, with no turn running.
    pub items_after_ready: AtomicUsize,
    /// `probe` never answers.
    pub hang_probe: AtomicBool,
    /// Probes started.
    pub probes: AtomicUsize,
    /// The next `open` fails.
    pub fail_next_open: AtomicBool,
    /// Wakes every open session's event forwarder, which then drops the
    /// event channel: the driver "dies" without `fatal`.
    pub kill: Notify,
}

pub struct Wrap {
    inner: MockDriver,
    kind: String,
    pub hooks: Arc<Hooks>,
}

impl Wrap {
    pub fn new(kind: &str) -> Arc<Self> {
        Arc::new(Self {
            inner: MockDriver::new(),
            kind: kind.to_owned(),
            hooks: Arc::new(Hooks::default()),
        })
    }
}

fn item(n: usize) -> DriverEvent {
    DriverEvent::ItemStarted(ItemStartedEvent {
        item: DriverItem {
            id: format!("early-{n}"),
            parent_id: None,
            status: ItemStatus::InProgress,
            body: ItemBody::AgentMessage(AgentMessageItem {
                text: format!("early {n}"),
            }),
        },
    })
}

#[async_trait]
impl Driver for Wrap {
    fn descriptor(&self) -> DriverDescriptor {
        let mut d = self.inner.descriptor();
        d.kind = self.kind.as_str().into();
        d.name = format!("Wrapped {}", self.kind);
        d
    }

    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        self.hooks.probes.fetch_add(1, Ordering::SeqCst);
        if self.hooks.hang_probe.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        self.inner.probe(params).await
    }

    async fn open(
        &self,
        params: OpenParams,
        host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        if self.hooks.fail_next_open.swap(false, Ordering::SeqCst) {
            return Err(DriverError::Crashed {
                message: "the harness would not start".into(),
            });
        }
        self.hooks.opens.fetch_add(1, Ordering::SeqCst);
        let (tx, mut rx) = mpsc::channel::<DriverEvent>(256);
        let hooks = self.hooks.clone();
        tokio::spawn(async move {
            let mut first = true;
            loop {
                let next = tokio::select! {
                    e = rx.recv() => e,
                    () = hooks.kill.notified() => None,
                };
                let Some(mut e) = next else { break };
                if let DriverEvent::RequestOpened(r) = &mut e
                    && hooks.resumable.load(Ordering::SeqCst)
                {
                    r.request.liveness = Liveness::Resumable;
                }
                let ready = first && matches!(e, DriverEvent::Ready(_));
                first = false;
                if events.send(e).await.is_err() {
                    break;
                }
                if ready {
                    for n in 0..hooks.items_after_ready.load(Ordering::SeqCst) {
                        if events.send(item(n)).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let inner = self.inner.open(params, host, tx.clone()).await?;
        Ok(Box::new(WrapSession {
            inner,
            hooks: self.hooks.clone(),
            tx,
        }))
    }
}

struct WrapSession {
    inner: Box<dyn DriverSession>,
    hooks: Arc<Hooks>,
    tx: mpsc::Sender<DriverEvent>,
}

#[async_trait]
impl DriverSession for WrapSession {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.inner.start_turn(input).await
    }

    async fn interrupt(&mut self) -> Result<(), DriverError> {
        let error = self.hooks.interrupt_error.lock().unwrap().clone();
        if let Some(e) = error {
            let usage = self.hooks.complete_before_failing.lock().unwrap().clone();
            if let Some(usage) = usage {
                let done = DriverEvent::TurnCompleted(TurnCompletedEvent {
                    turn_id: "wrapped".into(),
                    stop_reason: StopReason::EndTurn,
                    usage: Some(usage),
                    error: None,
                });
                let _ = self.tx.send(done).await;
            }
            return Err(e);
        }
        self.inner.interrupt().await
    }

    async fn resolve_request(
        &mut self,
        request_id: &str,
        resolution: Resolution,
    ) -> Result<(), DriverError> {
        if self.hooks.accept_resolutions.load(Ordering::SeqCst) {
            self.hooks
                .resolved
                .lock()
                .unwrap()
                .push(request_id.to_owned());
            return Ok(());
        }
        self.inner.resolve_request(request_id, resolution).await
    }

    async fn set_config(
        &mut self,
        key: &str,
        value: ConfigValue,
    ) -> Result<ConfigEffect, DriverError> {
        if self.hooks.stall_set_config.load(Ordering::SeqCst) {
            self.hooks.entered.notify_one();
            self.hooks.release.notified().await;
        }
        self.inner.set_config(key, value).await
    }

    async fn close(self: Box<Self>) -> Result<(), DriverError> {
        self.hooks.closes.fetch_add(1, Ordering::SeqCst);
        self.inner.close().await
    }

    async fn steer(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.inner.steer(input).await
    }

    async fn fork(&mut self, at: Option<&str>) -> Result<ResumeToken, DriverError> {
        self.inner.fork(at).await
    }

    async fn rewind(&mut self, to: &str) -> Result<(), DriverError> {
        self.inner.rewind(to).await
    }
}
