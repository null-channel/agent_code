#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::methods::usage::{UsageGroup, UsageGroupBy, UsageSummaryResult};
use ac_usage::LocalZone;
use ac_usage::format::{summary_table, turns_table};
use common::*;
use pretty_assertions::assert_eq;
use serde_json::json;
use time::UtcOffset;

fn g(key: &str, label: Option<&str>, turns: u64, u: serde_json::Value) -> UsageGroup {
    UsageGroup {
        key: key.into(),
        label: label.map(str::to_owned),
        turns,
        usage: usage(u),
    }
}

#[test]
fn summary_table_layout() {
    let s = UsageSummaryResult {
        groups: vec![
            g(
                "a",
                None,
                2,
                json!({
                    "tokens": {"input": 18234, "output": 2210, "cache_read": 150112},
                    "cost": {"amount": 1.5, "currency": "USD", "source": "estimated"},
                    "billing": "subscription",
                    "duration_ms": {"total": 81234, "working": 61234, "waiting": 20000},
                    "tool_calls": 14,
                    "changes": {"files": 3, "added": 41, "removed": 12}
                }),
            ),
            g(
                "b",
                Some("Agent B"),
                1,
                json!({"cost": {"amount": 0.0421, "currency": "USD", "source": "reported"}, "billing": "metered"}),
            ),
        ],
        total: g(
            "",
            None,
            3,
            json!({
                "tokens": {"input": 18234, "output": 2210, "cache_read": 150112},
                "cost": {"amount": 1.5421, "currency": "USD", "source": "estimated"},
                "billing": "mixed",
                "duration_ms": {"total": 81234, "working": 61234, "waiting": 20000},
                "tool_calls": 14,
                "changes": {"files": 3, "added": 41, "removed": 12}
            }),
        ),
    };
    let expected = "\
Agent    Turns   In   Out  Cache read         Cost  Billing       Working  Waiting  Tool calls  Files    Lines
a            2  18k  2.2k        150k  about $1.50  subscription    1m 1s      20s          14      3  +41 -12
Agent B      1    —     —           —      $0.0421  metered             —        —           —      —        —
--------------------------------------------------------------------------------------------------------------
Total        3  18k  2.2k        150k  about $1.54  mixed           1m 1s      20s          14      3  +41 -12

about: estimated from list prices in the model catalog; not an exact charge.
subscription: included in subscription; the cost is about what it would be at API prices.
mixed: Billing differs between the turns in this total.
Files changed counts a file once for each turn that touched it.
—: not reported.
";
    let got = summary_table(&s, &UsageGroupBy::Agent);
    assert_eq!(got, expected);
}

#[test]
fn turns_table_uses_the_local_zone() {
    let p = project();
    let s = session(&p.id, "a");
    let mut row = ac_usage::finalize_turn(
        &estimator(),
        ac_usage::TurnUsageInput {
            context: context(&s, 1_795_910_400_000 + 23 * 3_600_000 + 30 * 60_000),
            model: Some("claude-test-1".into()),
            billing: None,
            reported: Some(usage(json!({
                "tokens": {"input": 1000, "output": 1000},
                "context": {"used": 48211, "size": 200000}
            }))),
            measured: ac_usage::Measured::default(),
        },
    );
    row.agent_id = "a".into();
    let zone = LocalZone::Fixed(UtcOffset::from_hms(2, 0, 0).unwrap());
    let t = turns_table(std::slice::from_ref(&row), &zone);
    let mut lines = t.lines();
    let header = lines.next().unwrap();
    assert!(header.starts_with("Started           Agent  Model          Kind"));
    assert!(header.ends_with("Context"));
    let line = lines.next().unwrap();
    assert!(
        line.starts_with("2026-11-30 01:30  a      claude-test-1  turn"),
        "{line}"
    );
    assert!(line.contains("about $0.018"), "{line}");
    assert!(line.ends_with("24%"), "{line}");
    assert!(t.contains("about: estimated"));
    assert!(!t.contains("Files changed counts"));
}
