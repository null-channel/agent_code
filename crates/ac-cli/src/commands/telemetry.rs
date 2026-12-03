//! `telemetry status | enable | disable | preview | log | reset-id`.

use ac_protocol::methods::{
    TelemetryLog, TelemetryLogParams, TelemetryPreview, TelemetryPreviewParams, TelemetryResetId,
    TelemetryResetIdParams, TelemetrySet, TelemetrySetParams, TelemetryStatus,
    TelemetryStatusParams, TelemetryStatusResult,
};

use super::Ctx;
use crate::cli::TelemetryCommand;
use crate::error::CliResult;
use crate::output::{Table, print_json, println_out, stdout_is_terminal};

/// `agentcode telemetry ...`.
pub async fn telemetry(ctx: &Ctx, cmd: TelemetryCommand) -> CliResult {
    let client = ctx.client().await?;
    match cmd {
        TelemetryCommand::Status => {
            let s = client
                .call::<TelemetryStatus>(TelemetryStatusParams {})
                .await?;
            show_status(ctx, &s)
        }
        TelemetryCommand::Enable | TelemetryCommand::Disable => {
            let enabled = matches!(cmd, TelemetryCommand::Enable);
            let s = client
                .call::<TelemetrySet>(TelemetrySetParams {
                    enabled,
                    idempotency_key: None,
                })
                .await?;
            show_status(ctx, &s)
        }
        TelemetryCommand::Preview => {
            let p = client
                .call::<TelemetryPreview>(TelemetryPreviewParams {})
                .await?;
            // The report itself is the output, in both modes.
            print_json(&p.report)
        }
        TelemetryCommand::Log => {
            let mut items = Vec::new();
            let mut cursor = None;
            loop {
                let page = client
                    .call::<TelemetryLog>(TelemetryLogParams {
                        cursor: cursor.take(),
                        limit: Some(100),
                    })
                    .await?;
                items.extend(page.items);
                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            if ctx.json() {
                return print_json(&items);
            }
            if items.is_empty() {
                return println_out("No reports have been sent from this server.");
            }
            for e in &items {
                println_out(&format!("Sent {}:", e.sent_at))?;
                println_out(&serde_json::to_string_pretty(&e.report)?)?;
            }
            Ok(())
        }
        TelemetryCommand::ResetId => {
            let s = client
                .call::<TelemetryResetId>(TelemetryResetIdParams::default())
                .await?;
            if ctx.json() {
                return print_json(&s);
            }
            println_out("The install id was replaced with a new random one.")
        }
    }
}

fn show_status(ctx: &Ctx, s: &TelemetryStatusResult) -> CliResult {
    if ctx.json() {
        return print_json(s);
    }
    let mut t = Table::new(["", ""]);
    t.row([
        "Telemetry".to_owned(),
        if s.enabled { "on" } else { "off" }.to_owned(),
    ]);
    t.row(["Why".to_owned(), s.reason.clone()]);
    t.row([
        "Endpoint".to_owned(),
        s.endpoint.clone().unwrap_or_else(|| "none".to_owned()),
    ]);
    t.row([
        "Last report".to_owned(),
        s.last_report_at
            .map_or_else(|| "never".to_owned(), |t| t.to_string()),
    ]);
    // The header row is empty; skip it.
    let text = t.render(stdout_is_terminal());
    println_out(text.trim_start_matches('\n').trim_start())
}
