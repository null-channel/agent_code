//! `ac-cli`: the `agentcode` binary. One binary is the daemon (`serve`), the
//! stdio bridge (`connect --stdio`) and the command-line interface.
//!
//! Owner: A3 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/clients.md` section 1; `docs/architecture.md`
//! sections 6 to 8 (D1, D14); `docs/metrics.md`.
//!
//! Map:
//!
//! - [`cli`]: the command line.
//! - [`serve`]: the server: configuration, drivers, listeners, signals.
//! - [`bridge`]: `connect --stdio`.
//! - [`remote`]: reaching a server (local socket with autostart, WebSocket,
//!   SSH) and a typed client.
//! - [`commands`]: `run`, `stop` and the management commands.
//! - [`build_time`]: when the program was built.
//! - [`output`], [`error`], [`paths`], [`claude`]: support.
//!
//! Output is a table or a sentence by default, JSON with `--json`. Errors go
//! to stderr with a non-zero status. Secrets are printed once, by the
//! command that shows them, and never logged.

mod bridge;
mod build_time;
mod claude;
mod cli;
mod commands;
mod error;
mod output;
mod paths;
mod remote;
mod serve;

use std::io::IsTerminal;
use std::process::ExitCode;

use clap::Parser;
use tracing_subscriber::EnvFilter;

use crate::cli::{Cli, Command};
use crate::commands::Ctx;
use crate::error::{CliError, CliResult};
use crate::paths::Dirs;

/// The environment variable that sets the log filter (`info`, `debug`,
/// `ac_server=debug`, ...).
const LOG_ENV: &str = "AGENTCODE_LOG";

fn init_logging(default: &str) {
    let filter = EnvFilter::try_from_env(LOG_ENV).unwrap_or_else(|_| EnvFilter::new(default));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_target(false)
        .try_init();
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = dispatch(cli);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if !e.message.is_empty() {
                output::eprintln_err(&format!("agentcode: {}", e.message));
            }
            ExitCode::from(e.code.max(1))
        }
    }
}

fn dispatch(cli: Cli) -> CliResult {
    let Cli { global, command } = cli;
    if matches!(command, Command::NativeWorker) {
        return serve::native_worker::run();
    }
    if let Command::SandboxWorker { command } = command {
        return serve::nono::worker(command);
    }
    if let Command::SandboxExec { command } = command {
        return serve::nono::exec(command);
    }
    let dirs = Dirs::from_env(global.socket.as_deref())?;
    match command {
        Command::Serve(args) => {
            init_logging("info");
            serve::run(args, dirs)
        }
        Command::Connect(_) => {
            // stdout carries the protocol; logs go to stderr only.
            init_logging("warn");
            let target = remote::target::resolve(&global, &dirs, true)?;
            let result = runtime()?.block_on(bridge::run(target, dirs));
            // Tokio reads stdin on a thread that cannot be interrupted;
            // leave without waiting for it.
            let code = match &result {
                Ok(()) => 0,
                Err(e) => {
                    output::eprintln_err(&format!("agentcode: {}", e.message));
                    i32::from(e.code.max(1))
                }
            };
            std::process::exit(code);
        }
        Command::Service(cmd) => {
            init_logging("warn");
            commands::service::service(&Ctx { global, dirs }, cmd)
        }
        other => {
            init_logging("warn");
            let ctx = Ctx { global, dirs };
            runtime()?.block_on(async {
                match client_command(&ctx, other).await {
                    // `unavailable`: name the computer, not its id.
                    Err(e) if e.machine.is_some() => {
                        Err(commands::machines::name_unavailable(&ctx, e).await)
                    }
                    other => other,
                }
            })
        }
    }
}

fn runtime() -> CliResult<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| CliError::new(format!("cannot start the runtime: {e}")))
}

async fn client_command(ctx: &Ctx, command: Command) -> CliResult {
    use commands::*;
    match command {
        Command::Run(args) => run::run(ctx, args).await,
        Command::Sessions(args) => list::sessions(ctx, args).await,
        Command::Agents(args) => list::agents(ctx, args).await,
        Command::Projects(args) => projects::projects(ctx, args).await,
        Command::Machines(args) => machines::machines(ctx, args).await,
        Command::Push(args) => push::push(ctx, args).await,
        Command::Pr(args) => push::pr(ctx, args).await,
        Command::Usage(args) => usage::usage(ctx, args).await,
        Command::Telemetry(cmd) => telemetry::telemetry(ctx, cmd).await,
        Command::Token(cmd) => auth::token(ctx, cmd).await,
        Command::Pair(args) => auth::pair(ctx, args).await,
        Command::Models(cmd) => models::models(ctx, cmd).await,
        Command::Doctor => doctor::doctor(ctx).await,
        Command::Setup(args) => setup::setup(ctx, args).await,
        Command::Stop(args) => stop::stop(ctx, args).await,
        Command::NativeWorker
        | Command::SandboxWorker { .. }
        | Command::SandboxExec { .. }
        | Command::Serve(_)
        | Command::Connect(_)
        | Command::Service(_) => Err(CliError::new("internal: command dispatched twice")),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    #[test]
    fn the_command_line_is_consistent() {
        super::Cli::command().debug_assert();
    }
}
