#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::methods::usage::{
    UsageFilter, UsageGroup, UsageGroupBy, UsagePurpose, UsageSummaryParams, UsageTurnsParams,
};
use ac_protocol::model::{Billing, CostSource, Usage};
use ac_store::{Error, SessionBatch, Store};
use common::*;
use serde_json::json;
use time::UtcOffset;

const DAY: i64 = 86_400_000;
/// 2026-11-29T00:00:00Z
const DAY1: i64 = 1_795_910_400_000;

fn usage(v: serde_json::Value) -> Usage {
    serde_json::from_value(v).unwrap()
}

struct Fixture {
    s1: ac_protocol::model::Session,
    s2: ac_protocol::model::Session,
}

/// s1 (agent a, model m1): a metered turn on day 1 and a rewound subscription
/// turn on day 2. s2 (agent b, model m2): a metered turn on day 1 at 23:30
/// UTC and a background title call.
async fn fixture(store: &Store) -> Fixture {
    let (_, mut s1) = setup(store).await;
    let p2 = project();
    store.insert_project(p2.clone()).await.unwrap();
    let mut s2 = session(&p2.id);
    s2.agent_id = "b".into();
    s2.title = Some("second".into());
    store
        .commit(SessionBatch::create(s2.clone()))
        .await
        .unwrap();
    s1.agent_id = "a".into();
    let mut b = SessionBatch::new(s1.id.clone());
    b.put_session(s1.clone());
    store.commit(b).await.unwrap();

    let t0 = turn(&s1.id, 0);
    let mut t1 = turn(&s1.id, 1);
    t1.rewound_at = Some(ts(DAY1 + 2 * DAY));
    let mut r0 = usage_row(
        &s1,
        Some(&t0.id),
        DAY1 + 1_000,
        usage(json!({
            "tokens": {"input": 10, "output": 4},
            "cost": {"amount": 1.0, "currency": "USD", "source": "reported"},
            "billing": "metered", "context": {"used": 100, "size": 1000},
            "duration_ms": {"total": 10, "working": 8, "waiting": 2},
            "tool_calls": 3, "changes": {"files": 2, "added": 10, "removed": 1}
        })),
    );
    r0.agent_id = "a".into();
    let mut r1 = usage_row(
        &s1,
        Some(&t1.id),
        DAY1 + DAY + 1_000,
        usage(json!({
            "tokens": {"input": 5, "cache_read": 50},
            "cost": {"amount": 0.5, "currency": "USD", "source": "estimated"},
            "billing": "subscription", "context": {"used": 200, "size": 1000},
            "changes": {"files": 3, "added": 1, "removed": 0}
        })),
    );
    r1.agent_id = "a".into();
    let mut b = SessionBatch::new(s1.id.clone());
    b.put_turn(t0)
        .put_turn(t1)
        .insert_usage(r0)
        .insert_usage(r1);
    s1 = store.commit(b).await.unwrap().session;

    let t2 = turn(&s2.id, 0);
    let mut r2 = usage_row(
        &s2,
        Some(&t2.id),
        DAY1 + DAY - 1_800_000,
        usage(json!({
            "tokens": {"input": 7}, "billing": "metered"
        })),
    );
    r2.model = Some("m2".into());
    let mut bg = usage_row(
        &s2,
        None,
        DAY1 + DAY - 1_000_000,
        usage(json!({"tokens": {"input": 1}})),
    );
    bg.purpose = UsagePurpose::Title;
    bg.model = Some("m2".into());
    let mut b = SessionBatch::new(s2.id.clone());
    b.put_turn(t2).insert_usage(r2).insert_usage(bg);
    s2 = store.commit(b).await.unwrap().session;
    Fixture { s1, s2 }
}

async fn summary(
    store: &Store,
    by: UsageGroupBy,
    filter: Option<UsageFilter>,
) -> (Vec<UsageGroup>, UsageGroup) {
    let r = store
        .usage_summary(
            UsageSummaryParams {
                group_by: by,
                since: None,
                until: None,
                filter,
            },
            UtcOffset::UTC,
        )
        .await
        .unwrap();
    (r.groups, r.total)
}

fn input(g: &UsageGroup) -> Option<u64> {
    g.usage.tokens.and_then(|t| t.input)
}

async fn rollups_by_session_project_and_agent(store: Store) {
    let f = fixture(&store).await;
    for by in [
        UsageGroupBy::Session,
        UsageGroupBy::Project,
        UsageGroupBy::Agent,
    ] {
        let (groups, total) = summary(&store, by.clone(), None).await;
        assert_eq!(groups.len(), 2, "{by}");
        // Largest cost first.
        let (g1, g2) = (&groups[0], &groups[1]);
        assert_eq!(g1.turns, 2, "rewound turns stay counted");
        assert_eq!(input(g1), Some(15));
        assert_eq!(g1.usage.tokens.unwrap().cache_read, Some(50));
        assert_eq!(
            g1.usage.tokens.unwrap().reasoning,
            None,
            "unreported stays absent"
        );
        assert_eq!(g1.usage.billing, Some(Billing::Mixed));
        assert_eq!(
            g1.usage.context.unwrap().used,
            200,
            "context is the latest value"
        );
        assert_eq!(
            g1.usage.changes.unwrap().files,
            5,
            "files are summed per turn"
        );
        assert_eq!(g1.usage.tool_calls, Some(3));
        assert_eq!(g1.usage.duration_ms.unwrap().total, 10);
        let cost = g1.usage.cost.clone().unwrap();
        assert!((cost.amount - 1.5).abs() < 1e-9);
        assert_eq!(cost.source, CostSource::Estimated);
        assert_eq!(g2.turns, 1, "background rows are not turns");
        assert_eq!(input(g2), Some(8), "background rows are counted");
        assert_eq!(g2.usage.billing, Some(Billing::Metered));
        assert!(g2.usage.cost.is_none());
        assert_eq!(total.key, "");
        assert_eq!(total.turns, 3);
        assert_eq!(input(&total), Some(23));
        assert_eq!(total.usage.billing, Some(Billing::Mixed));
    }
    let (groups, _) = summary(&store, UsageGroupBy::Session, None).await;
    assert_eq!(groups[0].key, f.s1.id.to_string());
    assert_eq!(groups[0].label.as_deref(), Some("A session"));
    assert_eq!(groups[1].label.as_deref(), Some("second"));
    let (groups, _) = summary(&store, UsageGroupBy::Agent, None).await;
    assert_eq!(groups[0].key, "a");
    let (groups, _) = summary(&store, UsageGroupBy::Project, None).await;
    assert_eq!(groups[0].key, f.s1.project_id.to_string());
    assert_eq!(groups[0].label.as_deref(), Some("app"));

    // The session row's totals follow the same rules.
    assert_eq!(f.s1.usage.tokens.unwrap().input, Some(15));
    assert_eq!(f.s1.usage.billing, Some(Billing::Mixed));
    assert_eq!(f.s2.usage.tokens.unwrap().input, Some(8));
}

async fn rollups_by_model_and_day(store: Store) {
    let f = fixture(&store).await;
    let (groups, _) = summary(&store, UsageGroupBy::Model, None).await;
    let keys: Vec<_> = groups.iter().map(|g| g.key.as_str()).collect();
    assert_eq!(keys, vec!["m1", "m2"]);

    let (groups, _) = summary(&store, UsageGroupBy::Day, None).await;
    let mut days: Vec<_> = groups.iter().map(|g| (g.key.clone(), input(g))).collect();
    days.sort();
    assert_eq!(
        days,
        vec![
            ("2026-11-29".into(), Some(18)),
            ("2026-11-30".into(), Some(5))
        ]
    );
    // In UTC+1 the s2 rows (23:30 and 23:43 UTC) fall on the next day.
    let r = store
        .usage_summary(
            UsageSummaryParams {
                group_by: UsageGroupBy::Day,
                since: None,
                until: None,
                filter: None,
            },
            UtcOffset::from_hms(1, 0, 0).unwrap(),
        )
        .await
        .unwrap();
    let mut days: Vec<_> = r.groups.iter().map(|g| (g.key.clone(), input(g))).collect();
    days.sort();
    assert_eq!(
        days,
        vec![
            ("2026-11-29".into(), Some(10)),
            ("2026-11-30".into(), Some(13))
        ]
    );

    // Filters and time range.
    let (groups, total) = summary(
        &store,
        UsageGroupBy::Session,
        Some(UsageFilter {
            model: Some("m2".into()),
            ..Default::default()
        }),
    )
    .await;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].key, f.s2.id.to_string());
    assert_eq!(input(&total), Some(8));
    let r = store
        .usage_summary(
            UsageSummaryParams {
                group_by: UsageGroupBy::Session,
                since: Some(ts(DAY1 + DAY)),
                until: None,
                filter: None,
            },
            UtcOffset::UTC,
        )
        .await
        .unwrap();
    assert_eq!(input(&r.total), Some(5));
    let err = store
        .usage_summary(
            UsageSummaryParams {
                group_by: UsageGroupBy::Unknown("week".into()),
                since: None,
                until: None,
                filter: None,
            },
            UtcOffset::UTC,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
}

async fn turn_rows_are_paged_newest_first(store: Store) {
    let f = fixture(&store).await;
    let mut rows = Vec::new();
    let mut cursor = None;
    loop {
        let page = store
            .usage_turns(UsageTurnsParams {
                cursor: cursor.clone(),
                limit: Some(3),
                ..Default::default()
            })
            .await
            .unwrap();
        rows.extend(page.items);
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(rows.len(), 4);
    assert!(rows.windows(2).all(|w| w[0].started_at >= w[1].started_at));
    let bg = rows
        .iter()
        .find(|r| r.purpose == UsagePurpose::Title)
        .unwrap();
    assert!(bg.turn_id.is_none());
    let first = &rows[0];
    assert_eq!(first.session_id, f.s1.id);
    assert_eq!(first.usage.billing, Some(Billing::Subscription));
    assert_eq!(first.usage.context.unwrap().used, 200);

    let only = store
        .usage_turns(UsageTurnsParams {
            filter: Some(UsageFilter {
                session_id: Some(f.s2.id.clone()),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(only.items.len(), 2);
    let bad = store
        .usage_turns(UsageTurnsParams {
            cursor: Some("1:x".into()),
            ..Default::default()
        })
        .await;
    assert!(matches!(bad, Err(Error::InvalidCursor(_))));
    let totals = store
        .recompute_session_usage(f.s1.id.clone())
        .await
        .unwrap();
    assert_eq!(totals, f.s1.usage);
}

async fn usage_row_reloads_exactly(store: Store) {
    let (_, s) = setup(&store).await;
    let t = turn(&s.id, 0);
    let mut row = usage_row(
        &s,
        Some(&t.id),
        DAY1,
        usage(json!({
            "tokens": {"input": 1, "output": 2, "cache_read": 3, "cache_write": 4, "reasoning": 5},
            "cost": {"amount": 0.25, "currency": "USD", "source": "invoiced"},
            "billing": "barter", "context": {"used": 1, "size": 2},
            "duration_ms": {"total": 3, "working": 2, "waiting": 1}, "tool_calls": 0,
            "changes": {"files": 0, "added": 0, "removed": 0},
            "models": [{"model": "m1", "tokens": {"input": 1}}]
        })),
    );
    row.purpose = UsagePurpose::Unknown("eval".into());
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t).insert_usage(row.clone());
    store.commit(b).await.unwrap();
    let rows = store.usage_turns(Default::default()).await.unwrap().items;
    assert_eq!(rows, vec![row]);
}

/// Rows with unknown or absent billing do not make a total mixed: the
/// session row and every summary take the one known value.
async fn unknown_billing_does_not_mix_totals(store: Store) {
    let (_, s) = setup(&store).await;
    let t0 = turn(&s.id, 0);
    let t1 = turn(&s.id, 1);
    let t2 = turn(&s.id, 2);
    let rows = [
        usage_row(
            &s,
            Some(&t0.id),
            DAY1,
            usage(json!({"tokens": {"input": 1}, "billing": "unknown"})),
        ),
        usage_row(
            &s,
            Some(&t1.id),
            DAY1 + 1,
            usage(json!({"tokens": {"input": 2}, "billing": "subscription"})),
        ),
        usage_row(
            &s,
            Some(&t2.id),
            DAY1 + 2,
            usage(json!({"tokens": {"input": 3}})),
        ),
    ];
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t0).put_turn(t1).put_turn(t2.clone());
    for r in rows {
        b.insert_usage(r);
    }
    let s = store.commit(b).await.unwrap().session;
    assert_eq!(s.usage.billing, Some(Billing::Subscription));
    for by in [
        UsageGroupBy::Session,
        UsageGroupBy::Day,
        UsageGroupBy::Model,
    ] {
        let (groups, total) = summary(&store, by.clone(), None).await;
        assert_eq!(groups.len(), 1, "{by}");
        assert_eq!(groups[0].usage.billing, Some(Billing::Subscription), "{by}");
        assert_eq!(total.usage.billing, Some(Billing::Subscription), "{by}");
    }

    // A second known value makes it mixed.
    let mut b = SessionBatch::new(s.id.clone());
    b.insert_usage(usage_row(
        &s,
        Some(&t2.id),
        DAY1 + 2,
        usage(json!({"tokens": {"input": 3}, "billing": "metered"})),
    ));
    let s = store.commit(b).await.unwrap().session;
    assert_eq!(s.usage.billing, Some(Billing::Mixed));
    let (_, total) = summary(&store, UsageGroupBy::Session, None).await;
    assert_eq!(total.usage.billing, Some(Billing::Mixed));
}

/// Only unknown billing totals to unknown; none at all stays absent.
async fn billing_without_known_values(store: Store) {
    let (_, s) = setup(&store).await;
    let t0 = turn(&s.id, 0);
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t0.clone())
        .insert_usage(usage_row(&s, Some(&t0.id), DAY1, usage(json!({}))));
    let s = store.commit(b).await.unwrap().session;
    assert_eq!(s.usage.billing, None);
    let t1 = turn(&s.id, 1);
    let mut b = SessionBatch::new(s.id.clone());
    b.put_turn(t1.clone()).insert_usage(usage_row(
        &s,
        Some(&t1.id),
        DAY1 + 1,
        usage(json!({"billing": "unknown"})),
    ));
    let s = store.commit(b).await.unwrap().session;
    assert_eq!(s.usage.billing, Some(Billing::NotKnown));
    let (_, total) = summary(&store, UsageGroupBy::Session, None).await;
    assert_eq!(total.usage.billing, Some(Billing::NotKnown));
}

both!(
    rollups_by_session_project_and_agent,
    rollups_by_model_and_day,
    turn_rows_are_paged_newest_first,
    usage_row_reloads_exactly,
    unknown_billing_does_not_mix_totals,
    billing_without_known_values,
);
