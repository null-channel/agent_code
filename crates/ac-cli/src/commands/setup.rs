//! `agentcode setup`: the one-time telemetry question (metrics.md 2.1).
//!
//! It asks once, with No as the default, and the answer is recorded on the
//! server (`telemetry/set` marks the question answered), so it is never
//! asked again. Without a terminal and without `--telemetry`, it asks
//! nothing, records nothing and leaves telemetry off.

use std::io::IsTerminal;

use ac_protocol::methods::{
    TelemetrySet, TelemetrySetParams, TelemetryStatus, TelemetryStatusParams,
};
use serde_json::json;

use super::Ctx;
use crate::cli::{SetupArgs, YesNo};
use crate::error::{CliError, CliResult};
use crate::output::{print_json, println_out};

const QUESTION: &str = "\
agentcode can send the project an anonymous daily count of how it is used:
which kinds of agents ran, how many sessions and turns, and error counts.
Never prompts, code, paths, names or token counts. It is off unless you turn
it on, and `agentcode telemetry preview` shows exactly what would be sent.

Send anonymous usage counts? [y/N] ";

/// `agentcode setup`.
pub async fn setup(ctx: &Ctx, args: SetupArgs) -> CliResult {
    let client = ctx.client().await?;
    let status = client
        .call::<TelemetryStatus>(TelemetryStatusParams {})
        .await?;
    let prompted = status
        .detail
        .as_ref()
        .and_then(|d| d.get("prompted"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let answer = match args.telemetry {
        Some(a) => Some(a == YesNo::Yes),
        None if prompted => None,
        None if std::io::stdin().is_terminal() => Some(ask().await?),
        None => {
            if ctx.json() {
                return print_json(&json!({"asked": false, "enabled": status.enabled}));
            }
            return println_out(
                "Not asking about telemetry: there is no terminal to answer on. It stays off; \
                 run `agentcode setup --telemetry yes` or `agentcode telemetry enable` to turn it on.",
            );
        }
    };
    let Some(enabled) = answer else {
        if ctx.json() {
            return print_json(&json!({"asked": false, "enabled": status.enabled}));
        }
        return println_out(&format!(
            "Setup is done. Telemetry was already decided and is {}; `agentcode telemetry enable` \
             or `disable` changes it.",
            if status.enabled { "on" } else { "off" }
        ));
    };
    let s = client
        .call::<TelemetrySet>(TelemetrySetParams {
            enabled,
            idempotency_key: None,
        })
        .await?;
    if ctx.json() {
        return print_json(&json!({"asked": true, "enabled": s.enabled}));
    }
    println_out(if enabled {
        "Telemetry is on. `agentcode telemetry disable` turns it off."
    } else {
        "Telemetry stays off. You will not be asked again."
    })
}

async fn ask() -> CliResult<bool> {
    eprint!("{QUESTION}");
    let line = tokio::task::spawn_blocking(|| {
        let mut s = String::new();
        std::io::stdin().read_line(&mut s).map(|_| s)
    })
    .await
    .map_err(|e| CliError::new(e.to_string()))??;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}
