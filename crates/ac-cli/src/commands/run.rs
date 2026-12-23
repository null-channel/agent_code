//! `agentcode run "prompt"`: one turn without a user interface.
//!
//! Uses the project holding the current directory (adding the directory
//! as a project when none does), or with `--on COMPUTER` that computer's
//! checkout of the project's repository (see [`on`]), creates a session
//! with the chosen agent (pushing after every turn with `--auto-push`),
//! sends the prompt and prints the agent's text as it streams, or every
//! event as a JSON line with `--json`. The exit status says how the turn
//! ended: 0 completed, 1 failed, 130 interrupted (Ctrl-C interrupts the
//! turn on the server and waits for it to end), 3 when the agent waited
//! for an answer that no flag gave.

use ac_client::{Client, SessionUpdate, SubscribeOptions};
use ac_protocol::events::{Event, EventPayload};
use ac_protocol::methods::{
    AgentList, AgentListParams, AgentProbe, AgentProbeParams, SessionCreate, SessionCreateParams,
    TurnInterrupt, TurnInterruptParams, TurnStart, TurnStartParams,
};
use ac_protocol::model::{
    AgentInfo, Availability, ContentBlock, Request, RequestStatus, SessionConfig, TextBlock, Turn,
    TurnStatus,
};
use ac_protocol::sync::SessionSubscribeResult;
use ac_protocol::{AgentId, ProjectId, SessionId};
use tokio::signal::unix::SignalKind;

use super::Ctx;
use crate::cli::RunArgs;
use crate::error::{CliError, CliResult, EXIT_INTERRUPTED, EXIT_NEEDS_INPUT};
use crate::output::{eprintln_err, stdout_is_terminal};

mod answer;
mod describe;
mod on;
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
    let mut project = super::projects::holding_or_added(&client, &dir).await?;
    if let Some(computer) = &args.on {
        project = on::checkout(&client, project, computer).await?;
    }
    if project.local_config && !project.trusted {
        eprintln_err(&format!(
            "agentcode: note: this project has its own agent configuration (.agentcode/) that is \
             not trusted, so it is ignored; `agentcode projects trust {}` shows it and trusts it",
            project.root
        ));
    }
    let agent = pick_agent(
        &client,
        args.agent.as_deref(),
        &project.id,
        args.model.is_some(),
    )
    .await?;
    let config = (args.model.is_some() || args.auto_push).then(|| SessionConfig {
        model: args.model.clone(),
        auto_push: args.auto_push.then_some(true),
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
            Decision::Continue => {}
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

/// The agent asked for, or the first available one (checking agents
/// that have not been checked yet, in order).
async fn pick_agent(
    client: &Client,
    wanted: Option<&str>,
    project: &ProjectId,
    has_model: bool,
) -> CliResult<AgentInfo> {
    let agents = client
        .call::<AgentList>(AgentListParams {
            machine_id: None,
            project_id: Some(project.clone()),
        })
        .await?
        .agents;
    if let Some(id) = wanted {
        let id = AgentId::from(id);
        return agents.into_iter().find(|a| a.id == id).ok_or_else(|| {
            CliError::new(format!(
                "no agent `{id}`; `agentcode agents --project .` lists them"
            ))
        });
    }
    // A prompt-time model has no implicit provider. An unattended run
    // without --model must keep looking for an agent with a default.
    let ready = |a: &AgentInfo| {
        a.availability == Availability::Available
            && (has_model
                || !a.config.iter().any(|o| {
                    o.key == "model"
                        && o.kind == ac_protocol::model::ConfigOptionKind::Text
                        && o.default.is_none()
                }))
    };
    if let Some(a) = agents.iter().find(|a| ready(a)) {
        return Ok(a.clone());
    }
    for a in agents
        .iter()
        .filter(|a| a.availability == Availability::NotProbed)
    {
        let probed = client
            .call::<AgentProbe>(AgentProbeParams {
                machine_id: None,
                agent_id: a.id.clone(),
                project_id: Some(project.clone()),
            })
            .await?
            .agent;
        if ready(&probed) {
            return Ok(probed);
        }
    }
    Err(CliError::new(
        "no agent is available; `agentcode agents --probe` shows why, and --agent picks one",
    ))
}
