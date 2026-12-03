//! The formatter against the published vectors in `format-vectors.json`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use ac_protocol::model::{Billing, Cost, Usage};
use ac_usage::format::{
    self, CostView, DASH, UsageView, compact, cost_labels, cost_view, count, duration, labels,
    money, percent,
};
use pretty_assertions::assert_eq;
use serde::Deserialize;
use serde_json::Value;

fn vectors() -> Value {
    serde_json::from_str(format::VECTORS).unwrap()
}

fn cases(name: &str) -> Vec<Value> {
    let v = vectors();
    let list = v[name].as_array().unwrap().clone();
    assert!(!list.is_empty(), "no `{name}` vectors");
    list
}

fn out(case: &Value) -> &str {
    case["out"].as_str().unwrap()
}

#[test]
fn constants() {
    let v = vectors();
    assert_eq!(v["version"], 1);
    assert_eq!(v["dash"], DASH);
    let l = &v["labels"];
    assert_eq!(l["tokens"], labels::TOKENS);
    assert_eq!(l["cost"], labels::COST);
    assert_eq!(l["time"], labels::TIME);
    assert_eq!(l["turns"], labels::TURNS);
    assert_eq!(l["changes"], labels::CHANGES);
    assert_eq!(l["context"], labels::CONTEXT);
    let c = &v["cost_labels"];
    assert_eq!(c["reported"], cost_labels::REPORTED);
    assert_eq!(c["estimated"], cost_labels::ESTIMATED);
    assert_eq!(c["not_available"], cost_labels::NOT_AVAILABLE);
    assert_eq!(c["subscription"], cost_labels::SUBSCRIPTION);
    assert_eq!(c["mixed"], cost_labels::MIXED);
}

#[test]
fn count_vectors() {
    for c in cases("count") {
        assert_eq!(count(c["in"].as_u64().unwrap()), out(&c), "{c}");
    }
}

#[test]
fn compact_vectors() {
    for c in cases("compact") {
        assert_eq!(compact(c["in"].as_u64().unwrap()), out(&c), "{c}");
    }
}

#[test]
fn money_vectors() {
    for c in cases("money") {
        assert_eq!(money(c["in"].as_f64().unwrap()), out(&c), "{c}");
    }
}

#[test]
fn percent_vectors() {
    for c in cases("percent") {
        let used = c["in"]["used"].as_u64().unwrap();
        let size = c["in"]["size"].as_u64().unwrap();
        assert_eq!(percent(used, size), out(&c), "{c}");
    }
}

#[test]
fn duration_vectors() {
    for c in cases("duration") {
        assert_eq!(duration(c["in"].as_u64().unwrap()), out(&c), "{c}");
    }
}

#[derive(Deserialize)]
struct CostIn {
    cost: Option<Cost>,
    billing: Option<Billing>,
}

#[test]
fn cost_vectors() {
    for c in cases("cost") {
        let input: CostIn = serde_json::from_value(c["in"].clone()).unwrap();
        let expected: CostView = serde_json::from_value(c["out"].clone()).unwrap();
        assert_eq!(
            cost_view(input.cost.as_ref(), input.billing.as_ref()),
            expected,
            "{}",
            c["name"]
        );
    }
}

#[derive(Deserialize)]
struct UsageIn {
    usage: Usage,
    turns: Option<u64>,
}

#[test]
fn usage_vectors() {
    for c in cases("usage") {
        let input: UsageIn = serde_json::from_value(c["in"].clone()).unwrap();
        let expected: UsageView = serde_json::from_value(c["out"].clone()).unwrap();
        assert_eq!(
            UsageView::new(&input.usage, input.turns),
            expected,
            "{}",
            c["name"]
        );
    }
}

#[test]
fn estimates_never_read_as_exact_charges() {
    // Every estimated or subscription figure in the vectors says "about".
    for c in cases("cost") {
        let o = &c["out"];
        let label = o["label"].as_str().unwrap();
        let amount = o["amount"].as_str().unwrap();
        if amount != DASH && label != cost_labels::REPORTED {
            assert!(amount.starts_with("about "), "{c}");
        }
    }
}
