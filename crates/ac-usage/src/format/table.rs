//! Plain-text tables for the command line (`agentcode usage`).

use ac_protocol::methods::usage::{UsageGroup, UsageGroupBy, UsageRow, UsageSummaryResult};
use ac_protocol::model::{Billing, Usage};

use super::numbers::{DASH, compact_opt, count, count_opt, duration, percent};
use super::view::{cost_labels, cost_view, notes};
use crate::query::LocalZone;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Right,
}

/// Columns are separated by two spaces; numbers are right-aligned. Width is
/// counted in characters.
fn render(headers: &[(&str, Align)], body: &[Vec<String>], total: Option<&[String]>) -> String {
    let mut widths: Vec<usize> = headers.iter().map(|(h, _)| h.chars().count()).collect();
    for row in body.iter().map(Vec::as_slice).chain(total) {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    let line = |cells: &mut dyn Iterator<Item = &str>| -> String {
        let parts: Vec<String> = cells
            .zip(headers.iter().zip(&widths))
            .map(|(cell, ((_, align), w))| {
                let pad = w.saturating_sub(cell.chars().count());
                match align {
                    Align::Left => format!("{cell}{}", " ".repeat(pad)),
                    Align::Right => format!("{}{cell}", " ".repeat(pad)),
                }
            })
            .collect();
        let mut s = parts.join("  ");
        s.truncate(s.trim_end().len());
        s.push('\n');
        s
    };
    let mut out = line(&mut headers.iter().map(|(h, _)| *h));
    for row in body {
        out.push_str(&line(&mut row.iter().map(String::as_str)));
    }
    if let Some(total) = total {
        let rule: usize = widths.iter().sum::<usize>() + 2 * widths.len().saturating_sub(1);
        out.push_str(&"-".repeat(rule));
        out.push('\n');
        out.push_str(&line(&mut total.iter().map(String::as_str)));
    }
    out
}

fn lines(u: &Usage) -> String {
    match u.changes {
        Some(c) => format!("+{} -{}", count(c.added), count(c.removed)),
        None => DASH.to_owned(),
    }
}

fn billing(u: &Usage) -> String {
    u.billing
        .as_ref()
        .map_or_else(|| DASH.to_owned(), |b| b.as_str().to_owned())
}

/// The numeric cells shared by both tables.
fn usage_cells(u: &Usage) -> Vec<String> {
    let t = u.tokens.unwrap_or_default();
    vec![
        compact_opt(t.input),
        compact_opt(t.output),
        compact_opt(t.cache_read),
        cost_view(u.cost.as_ref(), u.billing.as_ref()).amount,
        billing(u),
        u.duration_ms
            .map_or_else(|| DASH.to_owned(), |d| duration(d.working)),
        u.duration_ms
            .map_or_else(|| DASH.to_owned(), |d| duration(d.waiting)),
        count_opt(u.tool_calls),
        count_opt(u.changes.map(|c| c.files)),
        lines(u),
    ]
}

const USAGE_HEADERS: [(&str, Align); 10] = [
    ("In", Align::Right),
    ("Out", Align::Right),
    ("Cache read", Align::Right),
    ("Cost", Align::Right),
    ("Billing", Align::Left),
    ("Working", Align::Right),
    ("Waiting", Align::Right),
    ("Tool calls", Align::Right),
    ("Files", Align::Right),
    ("Lines", Align::Right),
];

/// Footnotes for the cost wording and the non-summed members that appear.
fn footnotes<'a>(usages: impl Iterator<Item = &'a Usage>, files_note: bool) -> String {
    let (mut about, mut sub, mut mixed, mut files) = (false, false, false, false);
    for u in usages {
        let v = cost_view(u.cost.as_ref(), u.billing.as_ref());
        about |= v.amount.starts_with("about");
        sub |= v.label == cost_labels::SUBSCRIPTION;
        mixed |= u.billing == Some(Billing::Mixed);
        files |= u.changes.is_some();
    }
    let mut out = String::new();
    if about {
        out.push_str(
            "about: estimated from list prices in the model catalog; not an exact charge.\n",
        );
    }
    if sub {
        out.push_str(
            "subscription: included in subscription; the cost is about what it would be at API prices.\n",
        );
    }
    if mixed {
        out.push_str(&format!("mixed: {}\n", notes::MIXED));
    }
    if files && files_note {
        out.push_str(&format!("{}\n", notes::FILES));
    }
    out.push_str(&format!("{DASH}: not reported.\n"));
    out
}

/// The heading of the key column for a grouping.
pub fn group_heading(by: &UsageGroupBy) -> &str {
    match by {
        UsageGroupBy::Session => "Session",
        UsageGroupBy::Project => "Project",
        UsageGroupBy::Agent => "Agent",
        UsageGroupBy::Model => "Model",
        UsageGroupBy::Day => "Day",
        UsageGroupBy::Unknown(s) => s.as_str(),
    }
}

fn group_cells(g: &UsageGroup, name: String) -> Vec<String> {
    let mut cells = vec![name, count(g.turns)];
    cells.extend(usage_cells(&g.usage));
    cells
}

/// A summary as a table: one line per group, a rule, the total, then
/// footnotes for the wording used.
pub fn summary_table(summary: &UsageSummaryResult, by: &UsageGroupBy) -> String {
    let mut headers = vec![(group_heading(by), Align::Left), ("Turns", Align::Right)];
    headers.extend(USAGE_HEADERS);
    let body: Vec<Vec<String>> = summary
        .groups
        .iter()
        .map(|g| {
            let name = match (&g.label, g.key.is_empty()) {
                (Some(l), _) => l.clone(),
                (None, true) => DASH.to_owned(),
                (None, false) => g.key.clone(),
            };
            group_cells(g, name)
        })
        .collect();
    let total = group_cells(&summary.total, "Total".to_owned());
    let mut out = render(&headers, &body, Some(&total));
    out.push('\n');
    let usages = summary
        .groups
        .iter()
        .map(|g| &g.usage)
        .chain([&summary.total.usage]);
    out.push_str(&footnotes(usages, true));
    out
}

/// `YYYY-MM-DD HH:MM` in `zone`.
fn local_time(zone: &LocalZone, row: &UsageRow) -> String {
    let dt = row.started_at.datetime();
    let t = dt.to_offset(zone.offset_at(dt));
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute()
    )
}

/// Per-turn rows as a table, in the order given, with start times in
/// `zone`, then footnotes.
pub fn turns_table(rows: &[UsageRow], zone: &LocalZone) -> String {
    let mut headers = vec![
        ("Started", Align::Left),
        ("Agent", Align::Left),
        ("Model", Align::Left),
        ("Kind", Align::Left),
    ];
    headers.extend(USAGE_HEADERS);
    headers.push(("Context", Align::Right));
    let body: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let mut cells = vec![
                local_time(zone, r),
                r.agent_id.to_string(),
                r.model.clone().unwrap_or_else(|| DASH.to_owned()),
                r.purpose.as_str().to_owned(),
            ];
            cells.extend(usage_cells(&r.usage));
            cells.push(
                r.usage
                    .context
                    .map_or_else(|| DASH.to_owned(), |c| percent(c.used, c.size)),
            );
            cells
        })
        .collect();
    let mut out = render(&headers, &body, None);
    out.push('\n');
    out.push_str(&footnotes(rows.iter().map(|r| &r.usage), false));
    out
}
