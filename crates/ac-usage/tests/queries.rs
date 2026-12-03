#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_protocol::methods::usage::{
    UsageFilter, UsageGroup, UsageGroupBy, UsagePurpose, UsageRow, UsageSummaryParams,
    UsageTurnsParams,
};
use ac_protocol::model::{
    Billing, Changes, ContextUsage, CostSource, Durations, Session, StopReason, Turn, TurnStatus,
    Usage,
};
use ac_store::{SessionBatch, Store};
use ac_usage::export::{from_csv, from_json, to_csv, to_json};
use ac_usage::{
    ExportFormat, LocalZone, Measured, Timing, TurnUsageInput, UsageQueries, finalize_turn,
};
use common::*;
use pretty_assertions::assert_eq;
use serde_json::json;
use time::{OffsetDateTime, UtcOffset};

const HOUR: i64 = 3_600_000;
/// 2026-11-29T00:00:00Z
const DAY1: i64 = 1_795_910_400_000;
const DAY2: i64 = DAY1 + 24 * HOUR;

fn turn(row: &UsageRow, index: u32) -> Turn {
    Turn {
        id: row.turn_id.clone().unwrap(),
        session_id: row.session_id.clone(),
        index,
        status: TurnStatus::Completed,
        stop_reason: Some(StopReason::EndTurn),
        model: row.model.clone(),
        started_at: row.started_at,
        completed_at: Some(row.started_at),
        usage: row.usage.clone(),
        checkpoint: None,
        error: None,
        rewound_at: None,
    }
}

struct Fixture {
    a: Session,
    b: Session,
}

/// Session a (agent `a`):
/// - r0, day 1 23:30 UTC: metered, reported cost 1.0, everything measured;
/// - r1, day 2 00:30 UTC: subscription, cost estimated (3.0), later rewound;
/// - a title call, day 2 01:00 UTC: billing not known, cost estimated.
///
/// Session b (agent `b`): r3, day 1 12:00 UTC, nothing reported or measured.
async fn fixture(store: &Store) -> Fixture {
    let est = estimator();
    let a = setup(store, "a").await;
    let b = setup(store, "b").await;

    let r0 = finalize_turn(
        &est,
        TurnUsageInput {
            context: context(&a, DAY1 + 23 * HOUR + HOUR / 2),
            model: Some("claude-test-1".into()),
            billing: Some(Billing::Metered),
            reported: Some(usage(json!({
                "tokens": {"input": 10, "output": 4},
                "cost": {"amount": 1.0, "currency": "USD", "source": "reported"},
                "context": {"used": 100, "size": 1000}
            }))),
            measured: Measured {
                timing: Some(Timing {
                    total_ms: 10_000,
                    waiting_ms: 2_000,
                }),
                tool_calls: Some(3),
                changes: Some(Changes {
                    files: 2,
                    added: 10,
                    removed: 1,
                }),
            },
        },
    );
    let r1 = finalize_turn(
        &est,
        TurnUsageInput {
            context: context(&a, DAY2 + HOUR / 2),
            model: Some("claude-test-1".into()),
            billing: Some(Billing::Subscription),
            reported: Some(usage(json!({
                "tokens": {"input": 1000000, "output": 0},
                "context": {"used": 200, "size": 1000}
            }))),
            measured: Measured {
                changes: Some(Changes {
                    files: 3,
                    added: 1,
                    removed: 0,
                }),
                ..Measured::default()
            },
        },
    );
    let mut title_ctx = context(&a, DAY2 + HOUR);
    title_ctx.turn_id = None;
    title_ctx.purpose = UsagePurpose::Title;
    let title = finalize_turn(
        &est,
        TurnUsageInput {
            context: title_ctx,
            model: Some("gpt-test".into()),
            billing: None,
            reported: Some(usage(json!({"tokens": {"input": 1000000, "output": 0}}))),
            measured: Measured::default(),
        },
    );
    let r3 = finalize_turn(
        &est,
        TurnUsageInput {
            context: context(&b, DAY1 + 12 * HOUR),
            model: None,
            billing: None,
            reported: None,
            measured: Measured::default(),
        },
    );
    assert_eq!(
        r1.usage.cost.as_ref().unwrap().source,
        CostSource::Estimated
    );

    let mut batch = SessionBatch::new(a.id.clone());
    batch.put_turn(turn(&r0, 0)).put_turn(turn(&r1, 1));
    store.commit(batch).await.unwrap();
    insert(store, &a, vec![r0, r1.clone(), title]).await;
    // Undo r1 after its usage is recorded.
    let mut batch = SessionBatch::new(a.id.clone());
    batch.mark_turns_rewound(vec![r1.turn_id.clone().unwrap()], ts(DAY2 + 2 * HOUR));
    store.commit(batch).await.unwrap();

    let mut batch = SessionBatch::new(b.id.clone());
    batch.put_turn(turn(&r3, 0));
    store.commit(batch).await.unwrap();
    insert(store, &b, vec![r3]).await;
    Fixture { a, b }
}

fn params(group_by: UsageGroupBy) -> UsageSummaryParams {
    UsageSummaryParams {
        group_by,
        since: None,
        until: None,
        filter: None,
    }
}

fn group<'a>(groups: &'a [UsageGroup], key: &str) -> &'a UsageGroup {
    groups.iter().find(|g| g.key == key).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[tokio::test]
async fn totals_follow_the_rules() {
    let store = Store::open_in_memory().await.unwrap();
    let f = fixture(&store).await;
    let q = UsageQueries::new(store.clone(), LocalZone::utc());
    let s = q.summary(params(UsageGroupBy::Agent)).await.unwrap();

    // Largest cost first.
    assert_eq!(s.groups[0].key, "a");
    let a = group(&s.groups, "a");
    // The rewound turn counts; the title call counts in the numbers only.
    assert_eq!(a.turns, 2);
    let t = a.usage.tokens.unwrap();
    assert_eq!(t.input, Some(10 + 1_000_000 + 1_000_000));
    assert_eq!(t.output, Some(4));
    // Members no row reports stay missing.
    assert_eq!(t.cache_read, None);
    assert_eq!(t.cache_write, None);
    // 1.0 reported + 3.0 estimated + 1.0 estimated: an estimate overall.
    let cost = a.usage.cost.clone().unwrap();
    assert!(close(cost.amount, 5.0));
    assert_eq!(cost.source, CostSource::Estimated);
    // Billing differs.
    assert_eq!(a.usage.billing, Some(Billing::Mixed));
    // Context is the latest value, not a sum.
    assert_eq!(
        a.usage.context,
        Some(ContextUsage {
            used: 200,
            size: 1000
        })
    );
    // Files are a sum of per-turn counts.
    assert_eq!(
        a.usage.changes,
        Some(Changes {
            files: 5,
            added: 11,
            removed: 1
        })
    );
    assert_eq!(
        a.usage.duration_ms,
        Some(Durations {
            total: 10_000,
            working: 8_000,
            waiting: 2_000
        })
    );
    assert_eq!(a.usage.tool_calls, Some(3));

    // Nothing reported stays missing through totals: a dash, never zero.
    let b = group(&s.groups, "b");
    assert_eq!(b.turns, 1);
    assert_eq!(b.usage, Usage::default());

    assert_eq!(s.total.turns, 3);
    assert_eq!(s.total.usage.billing, Some(Billing::Mixed));
    assert!(close(s.total.usage.cost.unwrap().amount, 5.0));

    // The session's stored totals agree.
    let stored = store.session(f.a.id.clone()).await.unwrap().unwrap();
    assert_eq!(stored.usage, a.usage);
    let stored = store.session(f.b.id.clone()).await.unwrap().unwrap();
    assert_eq!(stored.usage.cost, None);
}

#[tokio::test]
async fn subscription_only_totals_stay_subscription() {
    let store = Store::open_in_memory().await.unwrap();
    let f = fixture(&store).await;
    let q = UsageQueries::new(store, LocalZone::utc());
    let mut p = params(UsageGroupBy::Session);
    p.since = Some(ts(DAY2));
    p.until = Some(ts(DAY2 + HOUR));
    let s = q.summary(p).await.unwrap();
    assert_eq!(s.groups.len(), 1);
    assert_eq!(s.groups[0].key, f.a.id.to_string());
    assert_eq!(s.groups[0].label.as_deref(), Some("A session"));
    assert_eq!(s.total.usage.billing, Some(Billing::Subscription));
    let cost = s.total.usage.cost.unwrap();
    assert_eq!(cost.source, CostSource::Estimated);
    assert!(close(cost.amount, 3.0));
}

fn day_keys(s: &ac_protocol::methods::usage::UsageSummaryResult) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = s.groups.iter().map(|g| (g.key.clone(), g.turns)).collect();
    v.sort();
    v
}

#[tokio::test]
async fn days_follow_the_local_zone() {
    let store = Store::open_in_memory().await.unwrap();
    fixture(&store).await;
    let day = |zone: LocalZone| {
        let q = UsageQueries::new(store.clone(), zone);
        async move { q.summary(params(UsageGroupBy::Day)).await.unwrap() }
    };
    let k = |s: &str, n: u64| (s.to_owned(), n);

    // UTC: r3 and r0 on the 29th; r1 and the title call on the 30th.
    let utc = day(LocalZone::utc()).await;
    assert_eq!(day_keys(&utc), vec![k("2026-11-29", 2), k("2026-11-30", 1)]);

    // One hour east: r0 (23:30 UTC) moves to the 30th.
    let east = day(LocalZone::Fixed(UtcOffset::from_hms(1, 0, 0).unwrap())).await;
    assert_eq!(
        day_keys(&east),
        vec![k("2026-11-29", 1), k("2026-11-30", 2)]
    );

    // One hour west: r1 (00:30 UTC) moves back to the 29th; the title call
    // (01:00 UTC) is exactly midnight on the 30th.
    let west = day(LocalZone::Fixed(UtcOffset::from_hms(-1, 0, 0).unwrap())).await;
    assert_eq!(
        day_keys(&west),
        vec![k("2026-11-29", 3), k("2026-11-30", 0)]
    );

    // A zone whose offset changes at 2026-11-30T00:00Z, from one hour east
    // to one hour west: r0 lands on the 30th and r1 on the 29th, which no
    // fixed offset does.
    let switch = OffsetDateTime::from_unix_timestamp(DAY2 / 1000).unwrap();
    let rule = LocalZone::Rule(Arc::new(move |at| {
        let h = if at < switch { 1 } else { -1 };
        UtcOffset::from_hms(h, 0, 0).unwrap()
    }));
    let ruled = day(rule).await;
    assert_eq!(
        day_keys(&ruled),
        vec![k("2026-11-29", 2), k("2026-11-30", 1)]
    );
    // r3 and r1 (3.0) on the 29th; r0 (1.0) and the title call (1.0) on the 30th.
    assert!(close(
        group(&ruled.groups, "2026-11-29")
            .usage
            .cost
            .clone()
            .unwrap()
            .amount,
        3.0
    ));
    assert!(close(
        group(&ruled.groups, "2026-11-30")
            .usage
            .cost
            .clone()
            .unwrap()
            .amount,
        2.0
    ));
    assert!(close(
        group(&utc.groups, "2026-11-29")
            .usage
            .cost
            .clone()
            .unwrap()
            .amount,
        1.0
    ));
    assert_eq!(ruled.total.turns, 3);

    // The in-memory path matches the store's for a fixed zone.
    let q = UsageQueries::new(
        store.clone(),
        LocalZone::Fixed(UtcOffset::from_hms(1, 0, 0).unwrap()),
    );
    let mem = q.summary_by_day(params(UsageGroupBy::Day)).await.unwrap();
    assert_eq!(mem, east);
}

#[tokio::test]
async fn filters_and_turn_pages() {
    let store = Store::open_in_memory().await.unwrap();
    let f = fixture(&store).await;
    let q = UsageQueries::new(store, LocalZone::utc());
    let page = q
        .turns(UsageTurnsParams {
            filter: Some(UsageFilter {
                agent_id: Some("a".into()),
                ..UsageFilter::default()
            }),
            limit: Some(2),
            ..UsageTurnsParams::default()
        })
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].purpose, UsagePurpose::Title);
    assert!(page.next_cursor.is_some());
    let rows = q
        .rows(
            None,
            None,
            Some(UsageFilter {
                session_id: Some(f.b.id.clone()),
                ..UsageFilter::default()
            }),
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].session_id, f.b.id);
}

#[tokio::test]
async fn rows_page_through_everything_oldest_first() {
    let store = Store::open_in_memory().await.unwrap();
    let s = setup(&store, "a").await;
    let est = estimator();
    let rows: Vec<UsageRow> = (0..1_005)
        .map(|i| {
            let mut c = context(&s, DAY1 + i);
            c.turn_id = None;
            c.purpose = UsagePurpose::Compaction;
            finalize_turn(
                &est,
                TurnUsageInput {
                    context: c,
                    model: None,
                    billing: None,
                    reported: None,
                    measured: Measured::default(),
                },
            )
        })
        .collect();
    insert(&store, &s, rows).await;
    let q = UsageQueries::new(store, LocalZone::utc());
    let all = q.rows(None, None, None).await.unwrap();
    assert_eq!(all.len(), 1_005);
    assert!(all.windows(2).all(|w| w[0].started_at < w[1].started_at));
}

#[tokio::test]
async fn export_round_trips() {
    let store = Store::open_in_memory().await.unwrap();
    let f = fixture(&store).await;
    // A row with awkward text and a per-model breakdown.
    let mut c = context(&f.b, DAY2 + 5 * HOUR);
    c.agent_id = "b".into();
    let odd = finalize_turn(
        &estimator(),
        TurnUsageInput {
            context: c,
            model: Some("odd, \"quoted\"\nmodel".into()),
            billing: Some(Billing::Metered),
            reported: Some(usage(json!({
                "tokens": {"cache_read": 7},
                "cost": {"amount": 0.1, "currency": "USD", "source": "reported"},
                "models": [
                    {"model": "x", "tokens": {"input": 1}},
                    {"model": "y", "cost": {"amount": 0.1, "currency": "USD", "source": "reported"}}
                ]
            }))),
            measured: Measured::default(),
        },
    );
    insert(&store, &f.b, vec![odd]).await;
    let q = UsageQueries::new(store, LocalZone::utc());
    let rows = q.rows(None, None, None).await.unwrap();
    assert_eq!(rows.len(), 5);

    let csv = to_csv(&rows).unwrap();
    assert!(
        csv.starts_with("turn_id,session_id,project_id,agent_id,driver,model,purpose,started_at,")
    );
    assert_eq!(from_csv(&csv).unwrap(), rows);
    let json = to_json(&rows).unwrap();
    assert_eq!(from_json(&json).unwrap(), rows);

    let mut buf = Vec::new();
    let n = q
        .export(&mut buf, None, None, None, ExportFormat::Csv)
        .await
        .unwrap();
    assert_eq!(n, 5);
    assert_eq!(String::from_utf8(buf).unwrap(), csv);
    assert_eq!(ExportFormat::parse("JSON"), Some(ExportFormat::Json));
    assert_eq!(ExportFormat::parse("xml"), None);
}

#[test]
fn csv_neutralises_formulas_and_round_trips() {
    let p = project();
    let s = session(&p.id, "mock");
    let names = [
        "=HYPERLINK(\"http://x\",\"y\")",
        "+1",
        "-2+3",
        "@SUM(A1)",
        "\tcmd",
        "\r=1",
        "'quoted",
        "''",
        "plain",
    ];
    let rows: Vec<UsageRow> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mut c = context(&s, 1_000 + i as i64);
            c.agent_id = (*name).into();
            finalize_turn(
                &estimator(),
                TurnUsageInput {
                    context: c,
                    model: Some((*name).to_owned()),
                    billing: Some(Billing::Metered),
                    reported: None,
                    measured: Measured::default(),
                },
            )
        })
        .collect();
    let csv = to_csv(&rows).unwrap();
    // No cell, quoted or not, starts with a formula character.
    for record in csv.split("\r\n").filter(|l| !l.is_empty()).skip(1) {
        let mut in_quotes = false;
        let mut start = true;
        for ch in record.chars() {
            if start && ch == '"' && !in_quotes {
                in_quotes = true;
                continue;
            }
            if start {
                assert!(
                    !matches!(ch, '=' | '+' | '-' | '@' | '\t' | '\r'),
                    "cell starts with {ch:?} in {record:?}"
                );
            }
            start = false;
            match ch {
                '"' => in_quotes = !in_quotes,
                ',' if !in_quotes => start = true,
                _ => {}
            }
        }
    }
    assert!(csv.contains(",'+1,"), "{csv}");
    assert!(csv.contains(",''quoted,"), "{csv}");
    assert!(csv.contains(",plain,"), "{csv}");
    assert_eq!(from_csv(&csv).unwrap(), rows);
}

#[test]
fn csv_rejects_bad_input() {
    assert!(from_csv("a,b\r\n").is_err());
    assert!(from_csv("\"unterminated").is_err());
    assert_eq!(from_csv("").unwrap(), Vec::<UsageRow>::new());
    let header = ac_usage::export::COLUMNS.join(",");
    assert!(from_csv(&format!("{header}\r\n1,2\r\n")).is_err());
}
