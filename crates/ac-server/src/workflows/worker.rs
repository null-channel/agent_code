//! One ordered queue per configured hook.
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use ac_protocol::{ErrorObject, SessionId};
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{Job, QUEUE};
use crate::config::workflows::Hook;
use crate::server::Shared;
use crate::server::session_agent::current_project;

#[derive(Default, serde::Serialize)]
pub(super) struct Activity {
    running: usize,
    queued: usize,
}

// Keep recent manual results separate when the same project button is
// used in several worktrees. No command output goes into the session feed.
#[derive(Default)]
pub(super) struct Progress {
    // Each hook runs one job at a time. Track live jobs independently of
    // manual results: automatic hooks can queue repeatedly for one session.
    running: Option<SessionId>,
    queued: VecDeque<SessionId>,
    latest: Option<String>,
    sessions: VecDeque<(SessionId, String)>,
}

impl Progress {
    fn record(&mut self, id: Option<&SessionId>, message: String) {
        if let Some(id) = id {
            self.sessions.retain(|(key, _)| key != id);
            self.sessions.push_front((id.clone(), message.clone()));
            self.sessions.truncate(QUEUE * 2);
        }
        self.latest = Some(message);
    }

    pub fn finish(&mut self, id: Option<&SessionId>, message: String) {
        self.running = None;
        self.record(id, message);
    }

    fn get(&self, id: Option<&SessionId>) -> Option<&str> {
        match id {
            Some(id) => self
                .sessions
                .iter()
                .find(|(key, _)| key == id)
                .map(|(_, s)| s.as_str()),
            None => self.latest.as_deref(),
        }
    }
}

pub(super) struct Worker {
    pub hook: Hook,
    tx: mpsc::Sender<Arc<Job>>,
    pub runs: u64,
    status: Arc<Mutex<Progress>>,
    task: JoinHandle<()>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Worker {
    pub fn start(shared: &Arc<Shared>, hook: &Hook) -> Self {
        let (tx, mut rx) = mpsc::channel::<Arc<Job>>(QUEUE);
        let status = Arc::new(Mutex::new(Progress::default()));
        let task = {
            let status = status.clone();
            let hook = hook.clone();
            let server = Arc::downgrade(shared);
            let dir = shared.config.config_dir.clone();
            tokio::spawn(async move {
                while let Some(job) = rx.recv().await {
                    let session = job.session.as_ref().map(|s| &s.id);
                    let id = session.filter(|_| hook.manual());
                    {
                        let mut progress = status.lock().unwrap_or_else(PoisonError::into_inner);
                        progress.running = session.and_then(|_| progress.queued.pop_front());
                        progress.record(id, "Running…".into());
                    }
                    let report = |message| {
                        status
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .record(id, message);
                    };
                    let message = match execute(&server, &hook, &dir, &job, report).await {
                        Ok(message) => message.into(),
                        Err(error) => {
                            tracing::warn!(event = %job.name, %error, "workflow failed");
                            format!("Failed · {error}")
                        }
                    };
                    status
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .finish(id, message);
                }
            })
        };
        Self {
            hook: hook.clone(),
            tx,
            status,
            task,
            runs: 0,
        }
    }

    pub fn status(&self, id: Option<&SessionId>) -> Option<String> {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .map(str::to_owned)
    }

    pub fn busy(&self, id: &SessionId) -> bool {
        self.status(Some(id))
            .is_some_and(|s| s == "Queued" || s.starts_with("Running"))
    }

    pub fn activity(&self, sessions: &mut BTreeMap<SessionId, Activity>) {
        let progress = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(id) = &progress.running {
            sessions.entry(id.clone()).or_default().running += 1;
        }
        for id in &progress.queued {
            sessions.entry(id.clone()).or_default().queued += 1;
        }
    }

    pub fn enqueue(&self, job: Arc<Job>) -> Result<(), ErrorObject> {
        // Publish Queued before the worker can publish Running, even on
        // another executor thread.
        let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        let permit = self
            .tx
            .try_reserve()
            .map_err(|_| ErrorObject::conflict("workflow queue full"))?;
        if let Some(session) = &job.session {
            status.queued.push_back(session.id.clone());
            if self.hook.manual() {
                status.record(Some(&session.id), "Queued".into());
            }
        }
        permit.send(job);
        Ok(())
    }

    pub fn start_push(&mut self, id: &SessionId) -> Result<Arc<Mutex<Progress>>, ErrorObject> {
        let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        if status.latest.as_deref() == Some("Running…") {
            return Err(ErrorObject::conflict("workflow already running"));
        }
        status.running = Some(id.clone());
        status.record(Some(id), "Running…".into());
        self.runs += 1;
        Ok(self.status.clone())
    }
}

async fn execute(
    server: &Weak<Shared>,
    hook: &Hook,
    dir: &str,
    job: &Job,
    report: impl Fn(String),
) -> io::Result<&'static str> {
    let server = || {
        server
            .upgrade()
            .ok_or_else(|| io::Error::other("server stopped"))
    };
    let session = || {
        job.session
            .as_ref()
            .ok_or_else(|| io::Error::other("no session"))
    };
    if let Some(deployment) = &hook.deployment {
        let session = session()?;
        let project = session.project_id.clone();
        if !server()?.projects.restricted.contains_key(&project) {
            return Err(io::Error::other(
                "enable the project sandbox and restart before deploying",
            ));
        }
        if !crate::sandbox::deployment_supported() {
            return Err(io::Error::other(
                "deployment requires Linux with Landlock ABI 9 or later to isolate host sockets",
            ));
        }
        let check = || async {
            let shared = server()?;
            let project = current_project(&shared, &session.project_id)
                .await
                .map_err(|e| io::Error::other(e.message))?;
            if !project.trusted || hook.project_id.as_ref() != Some(&project.id) {
                return Err(io::Error::other("deployment requires a trusted project"));
            }
            check_session(&shared, &session.id, job.seq).await
        };
        check().await?;
        let config_dir = std::path::PathBuf::from(dir);
        let spec = deployment.clone();
        let secrets = tokio::task::spawn_blocking(move || {
            crate::vault::for_deployment(&config_dir, &project, &spec)
        })
        .await
        .map_err(|_| io::Error::other("cannot open the deployment vault"))?
        .map_err(io::Error::other)?;
        let timeout = Duration::from_secs(hook.timeout_secs);
        if let Some(push) = &deployment.push {
            report("Running · registry push".into());
            let token = secrets
                .token
                .ok_or_else(|| io::Error::other("missing registry token"))?;
            tokio::time::timeout(timeout, super::registry::push(push, &token))
                .await
                .map_err(|_| io::Error::other("registry push timed out"))??;
        }
        if let Some(ssh) = &deployment.ssh {
            check().await?;
            report("Running · SSH deployment".into());
            let key = secrets
                .key
                .ok_or_else(|| io::Error::other("missing deployment key"))?;
            tokio::time::timeout(
                timeout,
                super::ssh::deploy(std::path::Path::new(dir), ssh, &key, hook.timeout_secs),
            )
            .await
            .map_err(|_| io::Error::other("SSH deployment timed out"))??;
        }
        return Ok("Succeeded");
    }
    for (index, command) in hook.commands().enumerate() {
        // Recheck trust at execution, including after time in the queue.
        let cwd = if hook.workspace {
            let session = session()?;
            let project = current_project(&server()?, &session.project_id)
                .await
                .map_err(|e| io::Error::other(e.message))?;
            if !project.trusted {
                return Err(io::Error::other("project is not trusted"));
            }
            if hook.manual() {
                check_session(&server()?, &session.id, job.seq).await?;
            }
            session
                .workspace
                .path()
                .ok_or_else(|| io::Error::other("workspace unavailable"))?
                .to_owned()
        } else {
            dir.to_owned()
        };
        if hook.manual() {
            report(format!(
                "Running · step {} of {}",
                index + 1,
                1 + hook.next_commands.len()
            ));
        }
        let status = run(command, hook.timeout_secs, &cwd, job)
            .await
            .map_err(|e| io::Error::other(format!("step {} · {e}", index + 1)))?;
        if !status.success() {
            return Err(io::Error::other(format!("step {} · {status}", index + 1)));
        }
    }
    if hook.archive {
        let shared = server()?;
        let session = session()?;
        if !hook.manual() && !crate::maintenance::outside_git(&shared, session).await {
            return Ok("Skipped archive · Git sessions wait for main");
        }
        crate::hub::call(&shared, &session.id, |reply| {
            crate::actor::Command::WorkflowArchive {
                seq: job.seq,
                reply,
            }
        })
        .await
        .map_err(|e| io::Error::other(e.message))?;
    }
    Ok("Succeeded")
}

async fn check_session(server: &Arc<Shared>, id: &SessionId, seq: u64) -> io::Result<()> {
    let current = crate::hub::call(server, id, |reply| crate::actor::Command::GetSession {
        reply,
    })
    .await
    .map_err(|e| io::Error::other(e.message))?;
    if current.last_seq != seq {
        return Err(io::Error::other("session changed, run the workflow again"));
    }
    Ok(())
}

// Drop also covers cancellation at server shutdown. A command may have
// left descendants behind even after its own successful exit.
pub(super) struct Group(Pid);

impl Group {
    pub(super) fn new(child: &tokio::process::Child) -> io::Result<Self> {
        child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw)
            .map(Self)
            .ok_or_else(|| io::Error::other("missing workflow process id"))
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let _ = kill_process_group(self.0, Signal::KILL);
    }
}

async fn run(
    command: &[String],
    timeout_secs: u64,
    dir: &str,
    job: &Job,
) -> io::Result<ExitStatus> {
    let Some((program, args)) = command.split_first() else {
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
    let group = Group::new(&child)?;
    let timeout = Duration::from_secs(timeout_secs);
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
