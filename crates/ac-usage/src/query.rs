//! `usage/summary` and `usage/turns` on top of the store, with calendar days
//! in the local time zone.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use ac_protocol::Timestamp;
use ac_protocol::methods::usage::{
    UsageFilter, UsageGroup, UsageGroupBy, UsagePurpose, UsageRow, UsageSummaryParams,
    UsageSummaryResult, UsageTurnsParams, UsageTurnsResult,
};
use ac_store::{Store, UsageTotals};
use time::{OffsetDateTime, UtcOffset};

use crate::error::Result;

/// The largest page the store returns.
const PAGE: u32 = 1000;

/// The time zone that defines a calendar day for `group_by: day`.
#[derive(Clone)]
pub enum LocalZone {
    /// One offset for every instant.
    Fixed(UtcOffset),
    /// The offset in force at each instant, for zones with daylight saving
    /// time. The function is given the UTC instant a row started at.
    Rule(Arc<dyn Fn(OffsetDateTime) -> UtcOffset + Send + Sync>),
}

impl LocalZone {
    /// UTC.
    pub fn utc() -> Self {
        Self::Fixed(UtcOffset::UTC)
    }

    /// The machine's current UTC offset, or UTC when it cannot be read.
    ///
    /// On Unix the `time` crate reads it only while the process has one
    /// thread, so call this before starting an async runtime. The offset is
    /// then fixed: days on the other side of a daylight-saving change are
    /// an hour off. Use [`LocalZone::Rule`] for exact days.
    pub fn detect() -> Self {
        Self::Fixed(UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC))
    }

    /// The offset in force at `at`.
    pub fn offset_at(&self, at: OffsetDateTime) -> UtcOffset {
        match self {
            Self::Fixed(o) => *o,
            Self::Rule(f) => f(at),
        }
    }

    /// The `YYYY-MM-DD` day `at` falls on in this zone.
    pub fn day_key(&self, at: Timestamp) -> String {
        let dt = at.datetime();
        let d = dt.to_offset(self.offset_at(dt)).date();
        format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
    }
}

impl fmt::Debug for LocalZone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(o) => f.debug_tuple("Fixed").field(o).finish(),
            Self::Rule(_) => f.write_str("Rule(..)"),
        }
    }
}

/// Usage queries over a store: what the `usage/*` handlers and the CLI call.
#[derive(Clone)]
pub struct UsageQueries {
    store: Store,
    zone: LocalZone,
}

impl fmt::Debug for UsageQueries {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsageQueries")
            .field("zone", &self.zone)
            .finish_non_exhaustive()
    }
}

impl UsageQueries {
    /// Queries over `store`, grouping days in `zone`.
    pub fn new(store: Store, zone: LocalZone) -> Self {
        Self { store, zone }
    }

    /// The zone days are grouped in.
    pub fn zone(&self) -> &LocalZone {
        &self.zone
    }

    /// `usage/summary`. Totals follow [`UsageTotals`]: rewound turns count,
    /// background rows count in the numbers but not in `turns`, and groups
    /// are ordered by cost, largest first, then by key.
    ///
    /// Days in a fixed zone are grouped by the store; days in a
    /// [`LocalZone::Rule`] zone are grouped here, row by row.
    pub async fn summary(&self, params: UsageSummaryParams) -> Result<UsageSummaryResult> {
        match (&params.group_by, &self.zone) {
            (UsageGroupBy::Day, LocalZone::Rule(_)) => self.summary_by_day(params).await,
            (_, LocalZone::Fixed(offset)) => Ok(self.store.usage_summary(params, *offset).await?),
            (_, LocalZone::Rule(f)) => {
                // Only `day` depends on the zone; any offset will do.
                let offset = f(OffsetDateTime::now_utc());
                Ok(self.store.usage_summary(params, offset).await?)
            }
        }
    }

    /// `usage/summary` grouped by day in memory. Public for callers that
    /// want this path with a fixed zone; [`UsageQueries::summary`] gives the
    /// same result.
    pub async fn summary_by_day(&self, params: UsageSummaryParams) -> Result<UsageSummaryResult> {
        let rows = self
            .rows(params.since, params.until, params.filter.clone())
            .await?;
        Ok(group_rows(&rows, |r| self.zone.day_key(r.started_at)))
    }

    /// `usage/turns`: one page, newest first.
    pub async fn turns(&self, params: UsageTurnsParams) -> Result<UsageTurnsResult> {
        Ok(self.store.usage_turns(params).await?)
    }

    /// Every row in the range and filter, oldest first (for export).
    pub async fn rows(
        &self,
        since: Option<Timestamp>,
        until: Option<Timestamp>,
        filter: Option<UsageFilter>,
    ) -> Result<Vec<UsageRow>> {
        let mut out = Vec::new();
        let mut cursor = None;
        loop {
            let page = self
                .store
                .usage_turns(UsageTurnsParams {
                    since,
                    until,
                    filter: filter.clone(),
                    cursor,
                    limit: Some(PAGE),
                })
                .await?;
            out.extend(page.items);
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        out.reverse();
        Ok(out)
    }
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

    fn group(&self, key: String) -> UsageGroup {
        UsageGroup {
            key,
            label: None,
            turns: self.turns,
            usage: self.totals.total(),
        }
    }
}

/// Groups rows by `key` with the summary's rules and order. Labels are not
/// filled in.
pub fn group_rows(rows: &[UsageRow], key: impl Fn(&UsageRow) -> String) -> UsageSummaryResult {
    let mut groups: BTreeMap<String, Acc> = BTreeMap::new();
    let mut total = Acc::default();
    for row in rows {
        groups.entry(key(row)).or_default().add(row);
        total.add(row);
    }
    let mut out: Vec<UsageGroup> = groups.into_iter().map(|(k, a)| a.group(k)).collect();
    let cost = |g: &UsageGroup| g.usage.cost.as_ref().map_or(0.0, |c| c.amount);
    out.sort_by(|a, b| cost(b).total_cmp(&cost(a)).then_with(|| a.key.cmp(&b.key)));
    UsageSummaryResult {
        groups: out,
        total: total.group(String::new()),
    }
}
