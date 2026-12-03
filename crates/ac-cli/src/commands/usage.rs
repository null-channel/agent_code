//! `usage` and `usage export`.

use std::io::Write;

use ac_protocol::Timestamp;
use ac_protocol::methods::{
    UsageGroupBy, UsageSummary, UsageSummaryParams, UsageSummaryResult, UsageTurns,
    UsageTurnsParams,
};
use ac_usage::ExportFormat;
use time::OffsetDateTime;

use super::Ctx;
use super::when::instant;
use crate::cli::{ExportFormatArg, GroupBy, Period, UsageArgs, UsageCommand};
use crate::error::{CliError, CliResult};
use crate::output::{
    Lines, eprintln_err, for_terminal, print_json, print_out, println_out, stdout_is_terminal,
};
use crate::paths::write_private_file;

/// How many rows each `usage/turns` page asks for.
const PAGE: u32 = 500;

fn group(by: GroupBy) -> UsageGroupBy {
    match by {
        GroupBy::Day => UsageGroupBy::Day,
        GroupBy::Agent => UsageGroupBy::Agent,
        GroupBy::Model => UsageGroupBy::Model,
        GroupBy::Project => UsageGroupBy::Project,
        GroupBy::Session => UsageGroupBy::Session,
    }
}

fn period(p: &Period) -> CliResult<(Option<Timestamp>, Option<Timestamp>)> {
    let now = OffsetDateTime::now_utc();
    let since = p.since.as_deref().map(|s| instant(s, now)).transpose()?;
    let until = p.until.as_deref().map(|s| instant(s, now)).transpose()?;
    Ok((since, until))
}

/// `agentcode usage`.
pub async fn usage(ctx: &Ctx, args: UsageArgs) -> CliResult {
    let (since, until) = period(&args.period)?;
    match args.command {
        Some(UsageCommand::Export { format, output }) => {
            export(ctx, since, until, format, output).await
        }
        None => summary(ctx, since, until, args.by).await,
    }
}

async fn summary(
    ctx: &Ctx,
    since: Option<Timestamp>,
    until: Option<Timestamp>,
    by: GroupBy,
) -> CliResult {
    let client = ctx.client().await?;
    let by = group(by);
    let result = client
        .call::<UsageSummary>(UsageSummaryParams {
            group_by: by.clone(),
            since,
            until,
            filter: None,
        })
        .await?;
    if ctx.json() {
        return print_json(&result);
    }
    if result.groups.is_empty() {
        return println_out("No usage in this period.");
    }
    let result = one_line_names(result, stdout_is_terminal());
    println_out(ac_usage::format::summary_table(&result, &by).trim_end())
}

/// Group names (session titles, model ids, ...) come from agents and other
/// clients: on a terminal each is made inert on one line, so none can
/// reach the terminal's controls or forge a row of the table.
fn one_line_names(mut result: UsageSummaryResult, terminal: bool) -> UsageSummaryResult {
    if terminal {
        for g in &mut result.groups {
            g.key = for_terminal(&g.key, true, Lines::Escape).into_owned();
            if let Some(l) = &mut g.label {
                *l = for_terminal(l, true, Lines::Escape).into_owned();
            }
        }
    }
    result
}

async fn export(
    ctx: &Ctx,
    since: Option<Timestamp>,
    until: Option<Timestamp>,
    format: ExportFormatArg,
    output: Option<std::path::PathBuf>,
) -> CliResult {
    let client = ctx.client().await?;
    let mut rows = Vec::new();
    let mut cursor = None;
    loop {
        let page = client
            .call::<UsageTurns>(UsageTurnsParams {
                since,
                until,
                filter: None,
                cursor: cursor.take(),
                limit: Some(PAGE),
            })
            .await?;
        rows.extend(page.items);
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    let format = match format {
        ExportFormatArg::Csv => ExportFormat::Csv,
        ExportFormatArg::Json => ExportFormat::Json,
    };
    let mut buf = Vec::new();
    ac_usage::export::write_rows(&mut buf, &rows, format)
        .map_err(|e| CliError::new(format!("export: {e}")))?;
    match output {
        Some(path) => {
            write_private_file(&path, &buf)
                .map_err(|e| CliError::new(format!("{}: {e}", path.display())))?;
            eprintln_err(&format!("Wrote {} rows to {}.", rows.len(), path.display()));
            Ok(())
        }
        None if stdout_is_terminal() => print_out(&String::from_utf8_lossy(&buf)),
        None => {
            // A pipe or a file: the bytes exactly as exported.
            let mut out = std::io::stdout().lock();
            match out.write_all(&buf).and_then(|()| out.flush()) {
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                other => Ok(other?),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ac_protocol::methods::UsageGroup;
    use ac_protocol::model::Usage;

    use super::*;

    fn group(key: &str, label: Option<&str>) -> UsageGroup {
        UsageGroup {
            key: key.to_owned(),
            label: label.map(str::to_owned),
            turns: 1,
            usage: Usage::default(),
        }
    }

    #[test]
    fn group_names_are_one_inert_line_on_a_terminal_only() {
        let title = "evil\u{1b}]0;PWNED\u{7}\nforged row";
        let result = UsageSummaryResult {
            groups: vec![group("ses_1", Some(title)), group("model\u{1b}[2J", None)],
            total: group("", None),
        };
        let shown = one_line_names(result.clone(), true);
        assert_eq!(
            shown.groups[0].label.as_deref(),
            Some("evil\\u001b]0;PWNED\\u0007\\nforged row")
        );
        assert_eq!(shown.groups[1].key, "model\\u001b[2J");
        assert_eq!(one_line_names(result.clone(), false), result);
    }
}
