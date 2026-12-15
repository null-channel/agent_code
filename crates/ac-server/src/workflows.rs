//! Live events to user-configured programs. Each hook has its own FIFO and
//! one worker, so a slow program cannot hold up an actor or another hook.
//! Jobs never go through a client subscription, replay, or relay.

use std::io;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::model::{Session, SessionSummary};
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::JoinHandle;

use crate::ServerConfig;
use crate::config::workflows::Hook;

const QUEUE: usize = 128;
const BYTE_BUDGET: usize = 32 * 1024 * 1024;

pub(crate) struct Hooks {
    workers: Vec<(Hook, mpsc::Sender<Arc<Job>>)>,
    budget: Arc<Semaphore>,
}

struct Job {
    name: String,
    input: Vec<u8>,
    session: Option<SessionSummary>,
    _bytes: OwnedSemaphorePermit,
}

impl Hooks {
    pub fn start(config: &ServerConfig, tasks: &mut Vec<JoinHandle<()>>) -> Self {
        let mut workers = Vec::new();
        for (index, hook) in config.workflows.hooks.iter().enumerate() {
            let (tx, mut rx) = mpsc::channel::<Arc<Job>>(QUEUE);
            workers.push((hook.clone(), tx));
            let hook = hook.clone();
            let dir = config.config_dir.clone();
            tasks.push(tokio::spawn(async move {
                while let Some(job) = rx.recv().await {
                    match run(&hook, &dir, &job).await {
                        Ok(status) if status.success() => {}
                        Ok(status) => tracing::warn!(hook = index, event = %job.name, %status, "workflow command failed"),
                        Err(error) => tracing::warn!(hook = index, event = %job.name, %error, "workflow command failed"),
                    }
                }
            }));
        }
        Self {
            workers,
            budget: Arc::new(Semaphore::new(BYTE_BUDGET)),
        }
    }

    pub fn dispatch(&self, event: &Event, session: Option<&Session>) {
        let name = event.event_type();
        let mut matching = self
            .workers
            .iter()
            .filter(|(h, _)| h.matches(name))
            .peekable();
        if matching.peek().is_none() {
            return;
        }
        // Materialize a JSON tree only for hooks with field filters. Build
        // it once even when multiple hooks need to inspect the same event.
        let filtered = matching.clone().any(|(h, _)| !h.when.is_empty());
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
        let session = match &event.payload {
            EventPayload::SessionCreated(d) => Some(d.session.clone()),
            EventPayload::SessionChanged(d) => Some(d.session.clone()),
            EventPayload::SessionDeleted(d) => Some(d.session.clone()),
            _ => session.map(SessionSummary::from),
        };
        let job = Arc::new(Job {
            name: name.to_owned(),
            input,
            session,
            _bytes: permit,
        });
        for (hook, tx) in matching {
            if let Some(v) = &value
                && !hook
                    .when
                    .iter()
                    .all(|(path, expected)| v.pointer(path) == Some(expected))
            {
                continue;
            }
            if tx.try_send(job.clone()).is_err() {
                tracing::warn!(event = name, "workflow queue unavailable, dropping event");
            }
        }
    }
}

// Drop also covers cancellation at server shutdown. A command may have
// left descendants behind even after its own successful exit.
struct Group(Pid);

impl Drop for Group {
    fn drop(&mut self) {
        let _ = kill_process_group(self.0, Signal::KILL);
    }
}

async fn run(hook: &Hook, dir: &str, job: &Job) -> io::Result<ExitStatus> {
    let Some((program, args)) = hook.command.split_first() else {
        return Err(io::Error::other("empty workflow command"));
    };
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .env_clear()
        .env("AGENTCODE_EVENT", &job.name)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    for key in [
        "HOME",
        "PATH",
        "USER",
        "LANG",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    if let Some(s) = &job.session {
        cmd.env("AGENTCODE_SESSION_ID", s.id.as_str())
            .env("AGENTCODE_PROJECT_ID", s.project_id.as_str())
            .env("AGENTCODE_AGENT_ID", s.agent_id.as_str());
        if let Some(path) = s.workspace.path() {
            cmd.env("AGENTCODE_WORKSPACE", path);
        }
    }
    let mut child = cmd.spawn()?;
    let pid = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::other("missing workflow process id"))?;
    let group = Group(pid);
    let timeout = Duration::from_secs(hook.timeout_secs);
    let result = tokio::time::timeout(timeout, async {
        if let Some(mut stdin) = child.stdin.take() {
            // A program may choose to use only the environment.
            if let Err(e) = stdin.write_all(&job.input).await
                && e.kind() != io::ErrorKind::BrokenPipe
            {
                return Err(e);
            }
        }
        child.wait().await
    })
    .await;
    drop(group);
    match result {
        Ok(status) => status,
        Err(_) => {
            let _ = child.wait().await;
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "workflow timed out",
            ))
        }
    }
}
