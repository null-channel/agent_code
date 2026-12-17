//! Live events to user-configured programs. Each hook has its own FIFO and
//! one worker, so a slow program cannot hold up an actor or another hook.
//! Jobs never go through a client subscription, replay, or relay.

pub(crate) mod editor;
pub(crate) mod merge;
mod worker;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::model::{Session, SessionSummary};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::config::{ArchiveAfterPush, Workflows, workflows::Hook};
use crate::server::Shared;
use worker::Worker;

const QUEUE: usize = 128;
const BYTE_BUDGET: usize = 32 * 1024 * 1024;

pub(crate) struct Hooks {
    active: Mutex<Active>,
    edit: tokio::sync::Mutex<()>,
    merges: tokio::sync::Mutex<()>,
    budget: Arc<Semaphore>,
}

#[derive(Default)]
struct Active {
    archive: ArchiveAfterPush,
    workers: Vec<Worker>,
    version: u64,
}

impl Active {
    fn settings(&self) -> Workflows {
        Workflows {
            archive_after_push: self.archive,
            hooks: self.workers.iter().map(|w| w.hook.clone()).collect(),
        }
    }
}

struct Job {
    name: String,
    input: Vec<u8>,
    session: Option<SessionSummary>,
    seq: u64,
    _bytes: OwnedSemaphorePermit,
}

fn applies(hook: &Hook, session: Option<&SessionSummary>) -> bool {
    // Both live event hooks and manual workflows run local programs.
    if session.is_some_and(|s| crate::questions::is_questions(&s.project_id)) {
        return false;
    }
    hook.project_id
        .as_ref()
        .is_none_or(|id| session.is_some_and(|s| &s.project_id == id))
}

impl Hooks {
    pub fn new() -> Self {
        Self {
            active: Mutex::default(),
            edit: tokio::sync::Mutex::new(()),
            merges: tokio::sync::Mutex::new(()),
            budget: Arc::new(Semaphore::new(BYTE_BUDGET)),
        }
    }

    fn state(&self) -> MutexGuard<'_, Active> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn archive_rule(&self) -> ArchiveAfterPush {
        self.state().archive
    }

    pub fn configure(&self, shared: &Arc<Shared>, config: &Workflows) {
        let mut state = self.state();
        let mut old = std::mem::take(&mut state.workers);
        state.workers = config
            .hooks
            .iter()
            .map(|hook| {
                if let Some(index) = old.iter().position(|w| &w.hook == hook) {
                    old.swap_remove(index)
                } else {
                    Worker::start(shared, hook)
                }
            })
            .collect();
        state.archive = config.archive_after_push;
        state.version += 1;
    }

    pub fn dispatch(&self, event: &Event, session: Option<&Session>) {
        let name = event.event_type();
        let state = self.state();
        let mut matching = state
            .workers
            .iter()
            .filter(|w| !w.hook.disabled && w.hook.matches(name))
            .peekable();
        if matching.peek().is_none() {
            return;
        }
        // Materialize a JSON tree only for hooks with field filters. Build
        // it once even when multiple hooks need to inspect the same event.
        let filtered = matching.clone().any(|w| !w.hook.when.is_empty());
        let value = if filtered {
            let Ok(value) = serde_json::to_value(event) else {
                tracing::warn!(event = name, "could not encode workflow event");
                return;
            };
            Some(value)
        } else {
            None
        };
        let encoded = match &value {
            Some(v) => serde_json::to_vec(v),
            None => serde_json::to_vec(event),
        };
        let Ok(mut input) = encoded else {
            tracing::warn!(event = name, "could not encode workflow event");
            return;
        };
        input.push(b'\n');
        let bytes = u32::try_from(input.len()).unwrap_or(u32::MAX);
        let Ok(permit) = self.budget.clone().try_acquire_many_owned(bytes) else {
            tracing::warn!(
                event = name,
                "workflow byte budget exhausted, dropping event"
            );
            return;
        };
        let session_seq = session.map_or(0, |s| s.last_seq);
        let session = match &event.payload {
            EventPayload::SessionCreated(d) => Some(d.session.clone()),
            EventPayload::SessionChanged(d) => Some(d.session.clone()),
            EventPayload::SessionDeleted(d) => Some(d.session.clone()),
            _ => session.map(SessionSummary::from),
        };
        let job = Arc::new(Job {
            name: name.to_owned(),
            input,
            seq: session_seq,
            session,
            _bytes: permit,
        });
        for worker in matching {
            let hook = &worker.hook;
            if !applies(hook, job.session.as_ref()) {
                continue;
            }
            if let Some(v) = &value
                && !hook
                    .when
                    .iter()
                    .all(|(path, expected)| v.pointer(path) == Some(expected))
            {
                continue;
            }
            if worker.tx.try_send(job.clone()).is_err() {
                tracing::warn!(event = name, "workflow queue unavailable, dropping event");
            }
        }
    }
}
