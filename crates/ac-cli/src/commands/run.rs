//! `agentcode run "prompt"`: one turn without a user interface.
//!
//! Uses the project holding the current directory (adding the directory
//! as a project when none does), creates a session with the chosen agent,
//! sends the prompt and prints the agent's text as it streams, or every
//! event as a JSON line with `--json`. The exit status says how the turn
//! ended: 0 completed, 1 failed, 130 interrupted (Ctrl-C interrupts the
//! turn on the server and waits for it to end), 3 when the agent waited
//! for an answer that no flag gave.

use std::path::{Path, PathBuf};

use ac_client::{Client, SessionUpdate, SubscribeOptions};
use ac_protocol::events::{Event, EventPayload};
use ac_protocol::methods::{
    AgentList, AgentListParams, AgentProbe, AgentProbeParams, ProjectAdd, ProjectAddParams,
    ProjectList, ProjectListParams, SessionCreate, SessionCreateParams, TurnInterrupt,
    TurnInterruptParams, TurnStart, TurnStartParams,
};
use ac_protocol::model::{
    AgentInfo, Availability, ContentBlock, Project, Request, RequestStatus, SessionConfig,
    TextBlock, Turn, TurnStatus,
};
use ac_protocol::sync::SessionSubscribeResult;
use ac_protocol::{AgentId, SessionId};
use tokio::signal::unix::SignalKind;

use super::Ctx;
use crate::cli::RunArgs;
use crate::error::{CliError, CliResult, EXIT_INTERRUPTED, EXIT_NEEDS_INPUT};
use crate::output::{eprintln_err, stdout_is_terminal};

mod answer;
mod describe;
mod printer;

use answer::{Decision, decide};
use describe::ToolCalls;
use printer::Printer;

/// `agentcode run`.
pub async fn run(ctx: &Ctx, args: RunArgs) -> CliResult {
    let dir = match &args.project {
        Some(p) => p.clone(),
        None => std::env::current_dir()?,
    };
    let dir = dir
        .canonicalize()
        .map_err(|e| CliError::new(format!("{}: {e}", dir.display())))?;
    let client = ctx.client().await?;
    let project = project_for(&client, &dir).await?;
    let agent = pick_agent(&client, args.agent.as_deref()).await?;
    let config = args.model.clone().map(|m| SessionConfig {
        model: Some(m),
        ..SessionConfig::default()
    });
    let session = client
        .call::<SessionCreate>(SessionCreateParams {
            project_id: project.id,
            agent_id: agent.id.clone(),
            workspace: None,
            config,
            title: None,
            idempotency_key: None,
        })
        .await?
        .session;
    let mut sub = client
        .subscribe_session(session.id.clone(), SubscribeOptions::default())
        .await?;
    client
        .call::<TurnStart>(TurnStartParams {
            session_id: session.id.clone(),
            input: vec![ContentBlock::Text(TextBlock {
                text: args.prompt.join(" "),
            })],
            idempotency_key: None,
        })
        .await?;

    // Ctrl-C interrupts the turn on the server (the agent would otherwise
    // keep working after this program is gone); a second one exits now.
    let mut sigint = tokio::signal::unix::signal(SignalKind::interrupt())?;
    let mut interrupting = false;

    let mut printer = Printer::new(ctx.json(), stdout_is_terminal());
    let mut runner = Runner {
        client: &client,
        session_id: session.id,
        args: &args,
        stopped: None,
        calls: ToolCalls::default(),
    };
    loop {
        let update = tokio::select! {
            u = sub.next() => u,
            _ = sigint.recv() => {
                if interrupting {
                    return Err(CliError::with_code(
                        "stopped waiting; the turn may still be ending on the server",
                        EXIT_INTERRUPTED,
                    ));
                }
                interrupting = true;
                eprintln_err("agentcode: interrupting the turn (Ctrl-C again to stop waiting)");
                // The turn may have just ended; its completion still comes.
                if let Err(e) = runner.interrupt().await {
                    eprintln_err(&format!("agentcode: {}", e.message));
                }
                continue;
            }
        };
        let Some(update) = update else { break };
        match update {
            SessionUpdate::Synced(SessionSubscribeResult::Snapshot(s)) => {
                for item in s.items.iter().chain(&s.in_flight) {
                    runner.calls.item(item);
                }
                for r in s
                    .requests
                    .iter()
                    .filter(|r| r.status == RequestStatus::Open)
                {
                    runner.on_request(r).await?;
                }
            }
            SessionUpdate::Synced(SessionSubscribeResult::Replay(r)) => {
                for ev in &r.events {
                    if let Some(turn) = runner.on_event(ev, &mut printer).await? {
                        return finish(&printer, turn, runner.stopped);
                    }
                }
            }
            SessionUpdate::Synced(_)
            | SessionUpdate::Skipped { .. }
            | SessionUpdate::Resyncing(_) => {}
            SessionUpdate::Event(ev) => {
                if let Some(turn) = runner.on_event(&ev, &mut printer).await? {
                    return finish(&printer, turn, runner.stopped);
                }
            }
            SessionUpdate::Ended(e) => return Err(e.into()),
        }
    }
    Err(CliError::unreachable(
        "the connection to the server ended before the turn did",
    ))
}

struct Runner<'a> {
    client: &'a Client,
    session_id: SessionId,
    args: &'a RunArgs,
    /// Why we stopped the turn ourselves, when we did.
    stopped: Option<String>,
    /// The session's tool calls, to show what a request would do.
    calls: ToolCalls,
}

impl Runner<'_> {
    /// Asks the server to interrupt the turn.
    async fn interrupt(&self) -> CliResult {
        self.client
            .call::<TurnInterrupt>(TurnInterruptParams {
                session_id: self.session_id.clone(),
                idempotency_key: None,
            })
            .await?;
        Ok(())
    }

    /// Handles one event; the finished turn when it was the last one.
    async fn on_event(&mut self, ev: &Event, printer: &mut Printer) -> CliResult<Option<Turn>> {
        printer.event(ev)?;
        self.calls.event(ev);
        match &ev.payload {
            EventPayload::RequestOpened(d) => self.on_request(&d.request).await?,
            EventPayload::TurnCompleted(d) => return Ok(Some(d.turn.clone())),
            _ => {}
        }
        Ok(None)
    }

    async fn on_request(&mut self, r: &Request) -> CliResult {
        if self.stopped.is_some() {
            return Ok(());
        }
        let call = self.calls.get(r.item_id.as_ref());
        match decide(r, self.args.permission, self.args.question, call) {
            Decision::Answer(resolution) => {
                self.client
                    .call::<ac_protocol::methods::RequestRespond>(
                        ac_protocol::methods::RequestRespondParams {
                            session_id: self.session_id.clone(),
                            request_id: r.id.clone(),
                            resolution,
                            idempotency_key: None,
                        },
                    )
                    .await?;
            }
            Decision::Stop(why) => {
                self.stopped = Some(why);
                self.interrupt().await?;
            }
        }
        Ok(())
    }
}

fn finish(printer: &Printer, turn: Turn, stopped: Option<String>) -> CliResult {
    printer.end()?;
    if let Some(why) = stopped {
        return Err(CliError::with_code(why, EXIT_NEEDS_INPUT));
    }
    match turn.status {
        TurnStatus::Completed => Ok(()),
        TurnStatus::Interrupted => Err(CliError::with_code(
            "the turn was interrupted",
            EXIT_INTERRUPTED,
        )),
        _ => Err(CliError::new(format!(
            "the turn failed: {}",
            turn.error.as_deref().unwrap_or("no reason given")
        ))),
    }
}

/// The project whose root holds `dir` (the deepest one), added when none
/// does.
async fn project_for(client: &Client, dir: &Path) -> CliResult<Project> {
    let projects = client
        .call::<ProjectList>(ProjectListParams {})
        .await?
        .projects;
    let best = projects
        .into_iter()
        .filter(|p| dir.starts_with(Path::new(&p.root)))
        .max_by_key(|p| p.root.len());
    if let Some(p) = best {
        return Ok(p);
    }
    let root: PathBuf = dir.to_path_buf();
    Ok(client
        .call::<ProjectAdd>(ProjectAddParams {
            root: root.to_string_lossy().into_owned(),
            name: None,
            idempotency_key: None,
        })
        .await?
        .project)
}

/// The agent asked for, or the first available one (checking agents
/// that have not been checked yet, in order).
async fn pick_agent(client: &Client, wanted: Option<&str>) -> CliResult<AgentInfo> {
    let agents = client
        .call::<AgentList>(AgentListParams::default())
        .await?
        .agents;
    if let Some(id) = wanted {
        let id = AgentId::from(id);
        return agents.into_iter().find(|a| a.id == id).ok_or_else(|| {
            CliError::new(format!("no agent `{id}`; `agentcode agents` lists them"))
        });
    }
    if let Some(a) = agents
        .iter()
        .find(|a| a.availability == Availability::Available)
    {
        return Ok(a.clone());
    }
    for a in agents
        .iter()
        .filter(|a| a.availability == Availability::NotProbed)
    {
        let probed = client
            .call::<AgentProbe>(AgentProbeParams {
                agent_id: a.id.clone(),
                project_id: None,
            })
            .await?
            .agent;
        if probed.availability == Availability::Available {
            return Ok(probed);
        }
    }
    Err(CliError::new(
        "no agent is available; `agentcode agents --probe` shows why, and --agent picks one",
    ))
}
