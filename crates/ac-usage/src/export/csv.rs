//! CSV export of usage rows: one header line, then one line per row, in the
//! column order of [`COLUMNS`] (metrics.md section 1.3 plus `purpose`,
//! the context columns and the per-model breakdown).
//!
//! RFC 4180: comma separated, CRLF line ends, fields quoted with `"` when
//! they contain a comma, quote, CR or LF, quotes doubled. An empty field is
//! a value that was not reported (never zero). Timestamps are RFC 3339 UTC;
//! cost amounts use the shortest decimal that reads back to the same number;
//! `models` is the per-model breakdown as JSON, empty when there is none.
//!
//! Formula neutralisation: a spreadsheet treats a cell that begins with
//! `=`, `+`, `-`, `@`, tab or carriage return as a formula, and model names,
//! ids and other text here come from agents and configuration. Such a field
//! is written with a leading `'`, which spreadsheets take as "text" and do
//! not display. A field that itself begins with `'` gets one too, so
//! [`from_csv`] can drop exactly one leading `'` from every field that has
//! one and read back the original value.

use std::io::Write;

use ac_protocol::Timestamp;
use ac_protocol::methods::usage::{UsagePurpose, UsageRow};
use ac_protocol::model::{
    Billing, Changes, ContextUsage, Cost, CostSource, Durations, ModelUsage, TokenUsage, Usage,
};

use crate::error::{Error, Result};

/// The CSV columns, in order.
pub const COLUMNS: [&str; 27] = [
    "turn_id",
    "session_id",
    "project_id",
    "agent_id",
    "driver",
    "model",
    "purpose",
    "started_at",
    "tokens_input",
    "tokens_output",
    "tokens_cache_read",
    "tokens_cache_write",
    "tokens_reasoning",
    "cost_amount",
    "cost_currency",
    "cost_source",
    "billing",
    "duration_total_ms",
    "duration_working_ms",
    "duration_waiting_ms",
    "tool_calls",
    "files_changed",
    "lines_added",
    "lines_removed",
    "context_used",
    "context_size",
    "models",
];

fn num(v: Option<u64>) -> String {
    v.map(|v| v.to_string()).unwrap_or_default()
}

fn fields(r: &UsageRow) -> Result<Vec<String>> {
    let u = &r.usage;
    let t = u.tokens.unwrap_or_default();
    let models = if u.models.is_empty() {
        String::new()
    } else {
        serde_json::to_string(&u.models)?
    };
    Ok(vec![
        r.turn_id
            .as_ref()
            .map(|t| t.to_string())
            .unwrap_or_default(),
        r.session_id.to_string(),
        r.project_id.to_string(),
        r.agent_id.to_string(),
        r.driver.to_string(),
        r.model.clone().unwrap_or_default(),
        r.purpose.as_str().to_owned(),
        r.started_at.to_string(),
        num(t.input),
        num(t.output),
        num(t.cache_read),
        num(t.cache_write),
        num(t.reasoning),
        u.cost
            .as_ref()
            .map(|c| c.amount.to_string())
            .unwrap_or_default(),
        u.cost
            .as_ref()
            .map(|c| c.currency.clone())
            .unwrap_or_default(),
        u.cost
            .as_ref()
            .map(|c| c.source.as_str().to_owned())
            .unwrap_or_default(),
        u.billing
            .as_ref()
            .map(|b| b.as_str().to_owned())
            .unwrap_or_default(),
        num(u.duration_ms.map(|d| d.total)),
        num(u.duration_ms.map(|d| d.working)),
        num(u.duration_ms.map(|d| d.waiting)),
        num(u.tool_calls),
        num(u.changes.map(|c| c.files)),
        num(u.changes.map(|c| c.added)),
        num(u.changes.map(|c| c.removed)),
        num(u.context.map(|c| c.used)),
        num(u.context.map(|c| c.size)),
        models,
    ])
}

/// Characters that make a spreadsheet read a cell as a formula, plus the
/// escape character itself.
const NEUTRALISE: [char; 7] = ['=', '+', '-', '@', '\t', '\r', '\''];

/// `field` with a leading `'` when it could be read as a formula.
fn neutralise(field: &str) -> std::borrow::Cow<'_, str> {
    if field.starts_with(NEUTRALISE) {
        format!("'{field}").into()
    } else {
        field.into()
    }
}

/// Reverses [`neutralise`].
fn restore(field: String) -> String {
    match field.strip_prefix('\'') {
        Some(rest) => rest.to_owned(),
        None => field,
    }
}

fn quote(field: &str) -> String {
    let field = neutralise(field);
    if field.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.into_owned()
    }
}

fn write_line(w: &mut impl Write, fields: &[String]) -> Result<()> {
    let line: Vec<String> = fields.iter().map(|f| quote(f)).collect();
    w.write_all(line.join(",").as_bytes())?;
    w.write_all(b"\r\n")?;
    Ok(())
}

/// Writes `rows` as CSV, header first.
pub fn write_csv<'a>(
    w: &mut impl Write,
    rows: impl IntoIterator<Item = &'a UsageRow>,
) -> Result<()> {
    let header: Vec<String> = COLUMNS.iter().map(|c| (*c).to_owned()).collect();
    write_line(w, &header)?;
    for r in rows {
        write_line(w, &fields(r)?)?;
    }
    Ok(())
}

/// `rows` as a CSV string.
pub fn to_csv(rows: &[UsageRow]) -> Result<String> {
    let mut buf = Vec::new();
    write_csv(&mut buf, rows)?;
    String::from_utf8(buf).map_err(|e| Error::Csv {
        line: 0,
        reason: e.to_string(),
    })
}

/// Splits CSV text into records of fields. Returns each record with the
/// 1-based line it starts on.
fn parse_records(text: &str) -> Result<Vec<(usize, Vec<String>)>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut line = 1;
    let mut start = 1;
    let mut chars = text.chars().peekable();
    let mut any = false;
    while let Some(c) = chars.next() {
        any = true;
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = false,
                '\n' => {
                    line += 1;
                    field.push(c);
                }
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            ',' => record.push(std::mem::take(&mut field)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                record.push(std::mem::take(&mut field));
                records.push((start, std::mem::take(&mut record)));
                line += 1;
                start = line;
                any = false;
            }
            _ => field.push(c),
        }
    }
    if quoted {
        return Err(Error::Csv {
            line,
            reason: "unterminated quoted field".to_owned(),
        });
    }
    if any {
        record.push(field);
        records.push((start, record));
    }
    Ok(records)
}

struct Fields<'a> {
    line: usize,
    values: &'a [String],
}

impl Fields<'_> {
    fn err(&self, col: usize, reason: impl std::fmt::Display) -> Error {
        Error::Csv {
            line: self.line,
            reason: format!("{}: {reason}", COLUMNS.get(col).copied().unwrap_or("?")),
        }
    }

    fn text(&self, col: usize) -> Option<&str> {
        self.values
            .get(col)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    fn required(&self, col: usize) -> Result<&str> {
        self.text(col).ok_or_else(|| self.err(col, "missing"))
    }

    fn uint(&self, col: usize) -> Result<Option<u64>> {
        self.text(col)
            .map(|s| s.parse::<u64>().map_err(|e| self.err(col, e)))
            .transpose()
    }

    fn id<T, E: std::fmt::Display>(
        &self,
        col: usize,
        parse: impl Fn(&str) -> std::result::Result<T, E>,
    ) -> Result<T> {
        parse(self.required(col)?).map_err(|e| self.err(col, e))
    }
}

fn row_from(f: &Fields<'_>) -> Result<UsageRow> {
    let tokens = TokenUsage {
        input: f.uint(8)?,
        output: f.uint(9)?,
        cache_read: f.uint(10)?,
        cache_write: f.uint(11)?,
        reasoning: f.uint(12)?,
    };
    let cost = match f.text(13) {
        Some(a) => Some(Cost {
            amount: a.parse::<f64>().map_err(|e| f.err(13, e))?,
            currency: f.text(14).unwrap_or(crate::estimate::USD).to_owned(),
            source: f.text(15).map_or(CostSource::Estimated, CostSource::parse),
        }),
        None => None,
    };
    let duration_ms = match f.uint(17)? {
        Some(total) => Some(Durations {
            total,
            working: f.uint(18)?.unwrap_or(0),
            waiting: f.uint(19)?.unwrap_or(0),
        }),
        None => None,
    };
    let changes = match f.uint(21)? {
        Some(files) => Some(Changes {
            files,
            added: f.uint(22)?.unwrap_or(0),
            removed: f.uint(23)?.unwrap_or(0),
        }),
        None => None,
    };
    let context = match (f.uint(24)?, f.uint(25)?) {
        (Some(used), Some(size)) => Some(ContextUsage { used, size }),
        _ => None,
    };
    let models: Vec<ModelUsage> = match f.text(26) {
        Some(j) => serde_json::from_str(j).map_err(|e| f.err(26, e))?,
        None => Vec::new(),
    };
    let started_at = f.id(7, Timestamp::parse)?;
    Ok(UsageRow {
        turn_id: f.text(0).map(|_| f.id(0, str::parse)).transpose()?,
        session_id: f.id(1, str::parse)?,
        project_id: f.id(2, str::parse)?,
        agent_id: f.required(3)?.into(),
        driver: f.required(4)?.into(),
        model: f.text(5).map(str::to_owned),
        purpose: f.text(6).map_or(UsagePurpose::Turn, UsagePurpose::parse),
        started_at,
        usage: Usage {
            tokens: (tokens != TokenUsage::default()).then_some(tokens),
            cost,
            billing: f.text(16).map(Billing::parse),
            context,
            duration_ms,
            tool_calls: f.uint(20)?,
            changes,
            models,
        },
    })
}

/// Reads rows back from [`to_csv`] output. The header must list
/// [`COLUMNS`] in order.
pub fn from_csv(text: &str) -> Result<Vec<UsageRow>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records = parse_records(text)?.into_iter();
    let Some((line, header)) = records.next() else {
        return Ok(Vec::new());
    };
    if header != COLUMNS {
        return Err(Error::Csv {
            line,
            reason: "header does not match the usage export columns".to_owned(),
        });
    }
    records
        .map(|(line, values)| {
            if values.len() != COLUMNS.len() {
                return Err(Error::Csv {
                    line,
                    reason: format!("expected {} fields, found {}", COLUMNS.len(), values.len()),
                });
            }
            let values: Vec<String> = values.into_iter().map(restore).collect();
            row_from(&Fields {
                line,
                values: &values,
            })
        })
        .collect()
}
