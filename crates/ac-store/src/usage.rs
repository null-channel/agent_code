//! Usage rows and rollups (metrics.md section 1.3; `usage/summary` and
//! `usage/turns`).

use std::collections::{BTreeMap, HashMap};

use ac_protocol::methods::usage::{
    UsageFilter, UsageGroup, UsageGroupBy, UsagePurpose, UsageRow, UsageSummaryParams,
    UsageSummaryResult, UsageTurnsParams, UsageTurnsResult,
};
use ac_protocol::model::{
    Billing, Changes, ContextUsage, Cost, CostSource, Durations, ModelUsage, TokenUsage, Usage,
};
use ac_protocol::{SessionId, Timestamp, TurnId};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, Row, params, params_from_iter};
use time::UtcOffset;

use crate::codec::{
    decode_cursor, encode_cursor, from_json_opt, id, int, limit, to_json, ts, uint_opt,
};
use crate::error::{Error, Result};
use crate::handle::Store;
use crate::totals::UsageTotals;

const T: &str = "usage_turn";

const COLS: &str = "id, turn_id, session_id, project_id, agent_id, driver, model, purpose, \
    started_ms, tokens_input, tokens_output, tokens_cache_read, tokens_cache_write, \
    tokens_reasoning, cost_amount, cost_currency, cost_source, billing, duration_total_ms, \
    duration_working_ms, duration_waiting_ms, tool_calls, files_changed, lines_added, \
    lines_removed, context_used, context_size, models";

fn opt_int(what: &'static str, v: Option<u64>) -> Result<Option<i64>> {
    v.map(|v| int(what, v)).transpose()
}

/// Inserts a row; a `turn` row replaces the turn's earlier `turn` row.
pub(crate) fn insert_row(c: &Connection, r: &UsageRow) -> Result<()> {
    if r.purpose == UsagePurpose::Turn
        && let Some(tid) = &r.turn_id
    {
        c.prepare_cached("DELETE FROM usage_turn WHERE turn_id = ?1 AND purpose = 'turn'")?
            .execute([tid.as_str()])?;
    }
    let u = &r.usage;
    let tk = u.tokens.unwrap_or_default();
    let models = if u.models.is_empty() {
        None
    } else {
        Some(to_json("usage models", &u.models)?)
    };
    let sql = format!(
        "INSERT INTO usage_turn ({}) VALUES (NULL, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, \
         ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)",
        COLS
    );
    c.prepare_cached(&sql)?.execute(params![
        r.turn_id.as_ref().map(TurnId::as_str),
        r.session_id.as_str(),
        r.project_id.as_str(),
        r.agent_id.as_str(),
        r.driver.as_str(),
        r.model,
        r.purpose.as_str(),
        r.started_at.unix_millis(),
        opt_int("tokens", tk.input)?,
        opt_int("tokens", tk.output)?,
        opt_int("tokens", tk.cache_read)?,
        opt_int("tokens", tk.cache_write)?,
        opt_int("tokens", tk.reasoning)?,
        u.cost.as_ref().map(|c| c.amount),
        u.cost.as_ref().map(|c| c.currency.as_str()),
        u.cost.as_ref().map(|c| c.source.as_str()),
        u.billing.as_ref().map(Billing::as_str),
        opt_int("duration", u.duration_ms.map(|d| d.total))?,
        opt_int("duration", u.duration_ms.map(|d| d.working))?,
        opt_int("duration", u.duration_ms.map(|d| d.waiting))?,
        opt_int("tool calls", u.tool_calls)?,
        opt_int("changes", u.changes.map(|c| c.files))?,
        opt_int("changes", u.changes.map(|c| c.added))?,
        opt_int("changes", u.changes.map(|c| c.removed))?,
        opt_int("context", u.context.map(|c| c.used))?,
        opt_int("context", u.context.map(|c| c.size))?,
        models,
    ])?;
    Ok(())
}

fn row_from_sql(r: &Row<'_>) -> Result<(i64, UsageRow)> {
    let rowid: i64 = r.get("id")?;
    let key = rowid.to_string();
    let k = key.as_str();
    let u = |name: &str| -> Result<Option<u64>> { uint_opt(T, k, r.get(name)?) };
    let tokens = TokenUsage {
        input: u("tokens_input")?,
        output: u("tokens_output")?,
        cache_read: u("tokens_cache_read")?,
        cache_write: u("tokens_cache_write")?,
        reasoning: u("tokens_reasoning")?,
    };
    let cost = match r.get::<_, Option<f64>>("cost_amount")? {
        Some(amount) => Some(Cost {
            amount,
            currency: r
                .get::<_, Option<String>>("cost_currency")?
                .unwrap_or_else(|| "USD".into()),
            source: r
                .get::<_, Option<String>>("cost_source")?
                .map_or(CostSource::Estimated, |s| CostSource::parse(&s)),
        }),
        None => None,
    };
    let durations = match u("duration_total_ms")? {
        Some(total) => Some(Durations {
            total,
            working: u("duration_working_ms")?.unwrap_or(0),
            waiting: u("duration_waiting_ms")?.unwrap_or(0),
        }),
        None => None,
    };
    let changes = match u("files_changed")? {
        Some(files) => Some(Changes {
            files,
            added: u("lines_added")?.unwrap_or(0),
            removed: u("lines_removed")?.unwrap_or(0),
        }),
        None => None,
    };
    let context = match (u("context_used")?, u("context_size")?) {
        (Some(used), Some(size)) => Some(ContextUsage { used, size }),
        _ => None,
    };
    let models: Option<Vec<ModelUsage>> = from_json_opt(T, k, r.get("models")?)?;
    let usage = Usage {
        tokens: (tokens != TokenUsage::default()).then_some(tokens),
        cost,
        billing: r
            .get::<_, Option<String>>("billing")?
            .map(|b| Billing::parse(&b)),
        context,
        duration_ms: durations,
        tool_calls: u("tool_calls")?,
        changes,
        models: models.unwrap_or_default(),
    };
    let turn_id: Option<String> = r.get("turn_id")?;
    let row = UsageRow {
        turn_id: turn_id.map(|t| id(T, k, &t)).transpose()?,
        session_id: id(T, k, &r.get::<_, String>("session_id")?)?,
        project_id: id(T, k, &r.get::<_, String>("project_id")?)?,
        agent_id: r.get::<_, String>("agent_id")?.as_str().into(),
        driver: r.get::<_, String>("driver")?.as_str().into(),
        model: r.get("model")?,
        purpose: UsagePurpose::parse(&r.get::<_, String>("purpose")?),
        started_at: ts(T, k, r.get("started_ms")?)?,
        usage,
    };
    Ok((rowid, row))
}

/// The session's totals over all its rows (rewound turns included).
pub(crate) fn session_totals(c: &Connection, sid: &SessionId) -> Result<Usage> {
    let sql =
        format!("SELECT {COLS} FROM usage_turn WHERE session_id = ?1 ORDER BY started_ms, id");
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query([sid.as_str()])?;
    let mut totals = UsageTotals::new();
    while let Some(r) = rows.next()? {
        let (_, row) = row_from_sql(r)?;
        totals.add(&row.usage, row.started_at);
    }
    Ok(totals.total())
}

/// Builds the `WHERE` clause for a time range and filter.
fn where_clause(
    since: Option<Timestamp>,
    until: Option<Timestamp>,
    filter: Option<&UsageFilter>,
) -> (String, Vec<SqlValue>) {
    let mut conds = vec!["1 = 1".to_owned()];
    let mut args: Vec<SqlValue> = Vec::new();
    let mut push = |cond: &str, v: SqlValue| {
        args.push(v);
        conds.push(format!("{cond} ?{}", args.len()));
    };
    if let Some(s) = since {
        push("started_ms >=", SqlValue::Integer(s.unix_millis()));
    }
    if let Some(u) = until {
        push("started_ms <", SqlValue::Integer(u.unix_millis()));
    }
    if let Some(f) = filter {
        if let Some(p) = &f.project_id {
            push("project_id =", SqlValue::Text(p.to_string()));
        }
        if let Some(s) = &f.session_id {
            push("session_id =", SqlValue::Text(s.to_string()));
        }
        if let Some(a) = &f.agent_id {
            push("agent_id =", SqlValue::Text(a.to_string()));
        }
        if let Some(m) = &f.model {
            push("model =", SqlValue::Text(m.clone()));
        }
    }
    (conds.join(" AND "), args)
}

fn group_key(row: &UsageRow, by: &UsageGroupBy, tz: UtcOffset) -> Result<String> {
    Ok(match by {
        UsageGroupBy::Session => row.session_id.to_string(),
        UsageGroupBy::Project => row.project_id.to_string(),
        UsageGroupBy::Agent => row.agent_id.to_string(),
        UsageGroupBy::Model => row.model.clone().unwrap_or_default(),
        UsageGroupBy::Day => {
            let d = row.started_at.datetime().to_offset(tz).date();
            format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
        }
        UsageGroupBy::Unknown(s) => {
            return Err(Error::InvalidArgument(format!("unknown group_by `{s}`")));
        }
    })
}

#[derive(Default)]
struct Acc {
    turns: u64,
    totals: UsageTotals,
}

impl Acc {
    fn add(&mut self, row: &UsageRow) {
        if row.purpose == UsagePurpose::Turn {
            self.turns += 1;
        }
        self.totals.add(&row.usage, row.started_at);
    }

    fn group(&self, key: String, label: Option<String>) -> UsageGroup {
        UsageGroup {
            key,
            label,
            turns: self.turns,
            usage: self.totals.total(),
        }
    }
}

fn summary(c: &Connection, p: &UsageSummaryParams, tz: UtcOffset) -> Result<UsageSummaryResult> {
    let (cond, args) = where_clause(p.since, p.until, p.filter.as_ref());
    let sql = format!("SELECT {COLS} FROM usage_turn WHERE {cond} ORDER BY started_ms, id");
    let mut st = c.prepare(&sql)?;
    let mut rows = st.query(params_from_iter(args))?;
    let mut groups: BTreeMap<String, Acc> = BTreeMap::new();
    let mut total = Acc::default();
    while let Some(r) = rows.next()? {
        let (_, row) = row_from_sql(r)?;
        let key = group_key(&row, &p.group_by, tz)?;
        groups.entry(key).or_default().add(&row);
        total.add(&row);
    }
    let labels = labels(c, &p.group_by, groups.keys())?;
    let mut out: Vec<UsageGroup> = groups
        .into_iter()
        .map(|(k, acc)| {
            let label = labels.get(&k).cloned();
            acc.group(k, label)
        })
        .collect();
    let cost = |g: &UsageGroup| g.usage.cost.as_ref().map_or(0.0, |c| c.amount);
    out.sort_by(|a, b| cost(b).total_cmp(&cost(a)).then_with(|| a.key.cmp(&b.key)));
    Ok(UsageSummaryResult {
        groups: out,
        total: total.group(String::new(), None),
    })
}

/// Display names for session (title) and project (name) keys.
fn labels<'a>(
    c: &Connection,
    by: &UsageGroupBy,
    keys: impl Iterator<Item = &'a String>,
) -> Result<HashMap<String, String>> {
    let sql = match by {
        UsageGroupBy::Session => "SELECT title FROM session WHERE id = ?1",
        UsageGroupBy::Project => "SELECT name FROM project WHERE id = ?1",
        _ => return Ok(HashMap::new()),
    };
    let mut st = c.prepare_cached(sql)?;
    let mut out = HashMap::new();
    for k in keys {
        let mut rows = st.query([k])?;
        if let Some(r) = rows.next()?
            && let Some(label) = r.get::<_, Option<String>>(0)?
        {
            out.insert(k.clone(), label);
        }
    }
    Ok(out)
}

fn turns_page(c: &Connection, p: &UsageTurnsParams) -> Result<UsageTurnsResult> {
    let (mut cond, mut args) = where_clause(p.since, p.until, p.filter.as_ref());
    if let Some(cur) = &p.cursor {
        let (ms, rowid) = decode_cursor(cur)?;
        let rowid: i64 = rowid
            .parse()
            .map_err(|_| Error::InvalidCursor(cur.clone()))?;
        args.push(SqlValue::Integer(ms));
        args.push(SqlValue::Integer(rowid));
        let (a, b) = (args.len() - 1, args.len());
        cond.push_str(&format!(
            " AND (started_ms < ?{a} OR (started_ms = ?{a} AND id < ?{b}))"
        ));
    }
    let lim = limit(p.limit, 100, 1000);
    args.push(SqlValue::Integer(lim + 1));
    let sql = format!(
        "SELECT {COLS} FROM usage_turn WHERE {cond} ORDER BY started_ms DESC, id DESC LIMIT ?{}",
        args.len()
    );
    let mut st = c.prepare(&sql)?;
    let mut rows = st.query(params_from_iter(args))?;
    let mut items = Vec::new();
    let mut next_cursor = None;
    let mut last: Option<(i64, i64)> = None;
    while let Some(r) = rows.next()? {
        let (rowid, row) = row_from_sql(r)?;
        if i64::try_from(items.len()).unwrap_or(i64::MAX) == lim {
            next_cursor = last.map(|(ms, id)| encode_cursor(ms, &id.to_string()));
            break;
        }
        last = Some((row.started_at.unix_millis(), rowid));
        items.push(row);
    }
    Ok(UsageTurnsResult { items, next_cursor })
}

impl Store {
    /// `usage/summary`: rows in the time range and filter, grouped, with
    /// totals formed by [`UsageTotals`] (rewound turns included, background
    /// rows included in the numbers but not in `turns`). Groups are ordered
    /// by cost, largest first, then by key. `tz` is the offset that defines a
    /// calendar day for `group_by: day` (the server's local offset).
    ///
    /// Fails with [`Error::InvalidArgument`] for a `group_by` this version
    /// does not know.
    pub async fn usage_summary(
        &self,
        params: UsageSummaryParams,
        tz: UtcOffset,
    ) -> Result<UsageSummaryResult> {
        self.read(move |c| summary(c, &params, tz)).await
    }

    /// `usage/turns`: the rows behind a summary, newest first, paged.
    /// Default page size 100, at most 1000.
    pub async fn usage_turns(&self, params: UsageTurnsParams) -> Result<UsageTurnsResult> {
        self.read(move |c| turns_page(c, &params)).await
    }

    /// Recomputes a session's stored `usage` totals from its rows and returns
    /// them. Batches with usage rows already do this; this is for repair.
    pub async fn recompute_session_usage(&self, session_id: SessionId) -> Result<Usage> {
        self.write(move |c| {
            let totals = session_totals(c, &session_id)?;
            let n = c.execute(
                "UPDATE session SET usage = ?2 WHERE id = ?1",
                params![session_id.as_str(), to_json("usage", &totals)?],
            )?;
            if n == 0 {
                return Err(Error::not_found("session", &session_id));
            }
            Ok(totals)
        })
        .await
    }
}
