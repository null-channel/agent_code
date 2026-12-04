#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_llm::Catalog;
use ac_protocol::methods::usage::UsagePurpose;
use ac_protocol::model::{Billing, Changes, Cost, CostSource, Durations, TokenUsage};
use ac_usage::{
    CostEstimator, Measured, Timing, TurnUsageInput, finalize_turn, live_usage, resolve_model,
};
use common::*;
use pretty_assertions::assert_eq;
use serde_json::json;

fn input(
    model: Option<&str>,
    billing: Option<Billing>,
    reported: serde_json::Value,
) -> TurnUsageInput {
    let p = project();
    let s = session(&p.id, "mock");
    TurnUsageInput {
        context: context(&s, 10_000),
        model: model.map(str::to_owned),
        billing,
        reported: (!reported.is_null()).then(|| usage(reported)),
        measured: Measured::default(),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

#[test]
fn reported_cost_is_kept() {
    let row = finalize_turn(
        &estimator(),
        input(
            Some("claude-test-1"),
            Some(Billing::Metered),
            json!({
                "tokens": {"input": 1000, "output": 500},
                "cost": {"amount": 0.9, "currency": "USD", "source": "reported"}
            }),
        ),
    );
    let cost = row.usage.cost.unwrap();
    assert_eq!(cost.source, CostSource::Reported);
    assert!(close(cost.amount, 0.9));
}

#[test]
fn missing_cost_is_estimated_and_labelled() {
    let row = finalize_turn(
        &estimator(),
        input(
            Some("claude-test-1"),
            Some(Billing::Metered),
            json!({"tokens": {"input": 1000, "output": 500, "cache_read": 10000, "cache_write": 2000}}),
        ),
    );
    let cost = row.usage.cost.unwrap();
    assert_eq!(cost.source, CostSource::Estimated);
    assert_eq!(cost.currency, "USD");
    // 1000*3 + 500*15 + 10000*0.3 + 2000*3.75, per million.
    assert!(close(
        cost.amount,
        (3000.0 + 7500.0 + 3000.0 + 7500.0) / 1e6
    ));
    assert_eq!(row.model.as_deref(), Some("claude-test-1"));
}

#[test]
fn not_available_when_nothing_to_estimate_from() {
    let est = estimator();
    // No tokens at all.
    let row = finalize_turn(&est, input(Some("claude-test-1"), None, json!(null)));
    assert_eq!(row.usage.cost, None);
    assert_eq!(row.usage.tokens, None);
    // Output not reported.
    let row = finalize_turn(
        &est,
        input(Some("claude-test-1"), None, json!({"tokens": {"input": 5}})),
    );
    assert_eq!(row.usage.cost, None);
    // Unknown model.
    let row = finalize_turn(
        &est,
        input(
            Some("mystery-1"),
            None,
            json!({"tokens": {"input": 5, "output": 5}}),
        ),
    );
    assert_eq!(row.usage.cost, None);
    // Model without prices.
    let row = finalize_turn(
        &est,
        input(
            Some("no-price"),
            None,
            json!({"tokens": {"input": 5, "output": 5}}),
        ),
    );
    assert_eq!(row.usage.cost, None);
    // A price needed for a non-zero count is unknown (no cache-write price).
    let row = finalize_turn(
        &est,
        input(
            Some("gpt-test"),
            None,
            json!({"tokens": {"input": 5, "output": 5, "cache_write": 1}}),
        ),
    );
    assert_eq!(row.usage.cost, None);
    // No model at all.
    let row = finalize_turn(
        &est,
        input(None, None, json!({"tokens": {"input": 5, "output": 5}})),
    );
    assert_eq!(row.usage.cost, None);
}

#[test]
fn invalid_reported_cost_falls_back_to_an_estimate() {
    let row = finalize_turn(
        &estimator(),
        input(
            Some("gpt-test"),
            None,
            json!({
                "tokens": {"input": 1000000, "output": 0},
                "cost": {"amount": -1.0, "currency": "USD", "source": "reported"}
            }),
        ),
    );
    let cost = row.usage.cost.unwrap();
    assert_eq!(cost.source, CostSource::Estimated);
    assert!(close(cost.amount, 1.0));
}

#[test]
fn unknown_cost_source_is_not_presented_as_reported() {
    let row = finalize_turn(
        &estimator(),
        input(
            None,
            None,
            json!({"cost": {"amount": 0.3, "currency": "USD", "source": "guessed"}}),
        ),
    );
    assert_eq!(row.usage.cost.unwrap().source, CostSource::Estimated);
}

#[test]
fn subscription_billing_keeps_an_estimate_at_api_prices() {
    let row = finalize_turn(
        &estimator(),
        input(
            Some("claude-test-1"),
            Some(Billing::Subscription),
            json!({"tokens": {"input": 1000000, "output": 0}, "billing": "metered"}),
        ),
    );
    assert_eq!(row.usage.billing, Some(Billing::Subscription));
    let cost = row.usage.cost.unwrap();
    assert_eq!(cost.source, CostSource::Estimated);
    assert!(close(cost.amount, 3.0));
}

#[test]
fn billing_falls_back_to_the_report_and_is_never_mixed() {
    let est = estimator();
    let row = finalize_turn(&est, input(None, None, json!({"billing": "subscription"})));
    assert_eq!(row.usage.billing, Some(Billing::Subscription));
    let row = finalize_turn(
        &est,
        input(None, Some(Billing::Mixed), json!({"billing": "mixed"})),
    );
    assert_eq!(row.usage.billing, None);
}

#[test]
fn per_model_costs_are_estimated_and_summed() {
    let est = estimator();
    let reported = json!({
        "tokens": {"input": 2000000, "output": 0},
        "models": [
            {"model": "claude-test-1", "tokens": {"input": 1000000, "output": 0}},
            {"model": "gpt-test", "tokens": {"input": 1000000, "output": 0},
             "cost": {"amount": 0.5, "currency": "USD", "source": "reported"}}
        ]
    });
    let row = finalize_turn(&est, input(Some("claude-test-1"), None, reported));
    let m = &row.usage.models;
    assert_eq!(m[0].cost.as_ref().unwrap().source, CostSource::Estimated);
    assert!(close(m[0].cost.as_ref().unwrap().amount, 3.0));
    assert_eq!(m[1].cost.as_ref().unwrap().source, CostSource::Reported);
    let total = row.usage.cost.unwrap();
    assert_eq!(total.source, CostSource::Estimated);
    assert!(close(total.amount, 3.5));

    // One model cannot be priced: the total is not available rather than
    // an understatement.
    let reported = json!({
        "tokens": {"input": 2, "output": 2},
        "models": [
            {"model": "claude-test-1", "tokens": {"input": 1, "output": 1}},
            {"model": "mystery", "tokens": {"input": 1, "output": 1}}
        ]
    });
    let row = finalize_turn(&est, input(Some("claude-test-1"), None, reported));
    assert!(row.usage.models[0].cost.is_some());
    assert_eq!(row.usage.models[1].cost, None);
    assert_eq!(row.usage.cost, None);
}

#[test]
fn the_only_per_model_entry_names_the_row_model() {
    let row = finalize_turn(
        &estimator(),
        input(None, None, json!({"models": [{"model": "gpt-test"}]})),
    );
    assert_eq!(row.model.as_deref(), Some("gpt-test"));
}

#[test]
fn one_per_model_entry_without_tokens_is_estimated_from_the_turn() {
    let est = estimator();
    let reported = json!({
        "tokens": {"input": 1000000, "output": 100000},
        "models": [{"model": "gpt-test"}]
    });
    // The configured model differs; the driver's entry names the model used.
    let row = finalize_turn(&est, input(Some("claude-test-1"), None, reported));
    let m = &row.usage.models[0];
    assert_eq!(m.tokens, None, "the entry's tokens stay the driver's");
    let mc = m.cost.as_ref().unwrap();
    assert_eq!(mc.source, CostSource::Estimated);
    assert!(close(mc.amount, 1.0 + 0.4), "{}", mc.amount);
    let total = row.usage.cost.unwrap();
    assert_eq!(total.source, CostSource::Estimated);
    assert!(close(total.amount, 1.4), "{}", total.amount);

    // A reported cost on the only entry is kept, not replaced.
    let reported = json!({
        "tokens": {"input": 1000000, "output": 0},
        "models": [{"model": "gpt-test",
                    "cost": {"amount": 0.25, "currency": "USD", "source": "reported"}}]
    });
    let row = finalize_turn(&est, input(None, None, reported));
    assert_eq!(row.usage.cost.unwrap().source, CostSource::Reported);

    // Two entries without tokens: still not available.
    let reported = json!({
        "tokens": {"input": 10, "output": 10},
        "models": [{"model": "gpt-test"}, {"model": "claude-test-1"}]
    });
    let row = finalize_turn(&est, input(None, None, reported));
    assert_eq!(row.usage.cost, None);

    // No turn tokens: nothing to estimate from.
    let row = finalize_turn(
        &est,
        input(None, None, json!({"models": [{"model": "gpt-test"}]})),
    );
    assert_eq!(row.usage.cost, None);
}

#[test]
fn turn_totals_never_use_the_per_request_long_context_tier() {
    // Bundled Claude Haiku 5.5: $0.10 / $0.50 per million at the base tier,
    // with a higher tier for requests over 100k input tokens. A turn of
    // several shorter requests summing to 180k is priced at the base tier.
    let est = CostEstimator::new(Arc::new(Catalog::bundled().unwrap()));
    let tokens = TokenUsage {
        input: Some(180_000),
        output: Some(2_000),
        ..TokenUsage::default()
    };
    let cost = est.estimate("claude-haiku-5-5", &tokens).unwrap();
    assert!(
        close(cost.amount, 180_000.0 * 0.1 / 1e6 + 2_000.0 * 0.5 / 1e6),
        "{}",
        cost.amount
    );
}

#[test]
fn measured_members_come_from_the_server() {
    let mut i = input(
        None,
        None,
        json!({
            "tokens": {},
            "tool_calls": 2,
            "context": {"used": 5, "size": 0},
            "duration_ms": {"total": 1, "working": 1, "waiting": 0},
            "changes": {"files": 9, "added": 9, "removed": 9}
        }),
    );
    let row = finalize_turn(&estimator(), i.clone());
    // Drivers do not report durations or changes; empty tokens and a
    // zero-size context are not reports.
    assert_eq!(row.usage.duration_ms, None);
    assert_eq!(row.usage.changes, None);
    assert_eq!(row.usage.tokens, None);
    assert_eq!(row.usage.context, None);
    assert_eq!(row.usage.tool_calls, Some(2));

    i.measured = Measured {
        timing: Some(Timing::between(ts(10_000), ts(91_234), 20_000)),
        tool_calls: Some(14),
        changes: Some(Changes {
            files: 3,
            added: 41,
            removed: 12,
        }),
    };
    let row = finalize_turn(&estimator(), i);
    assert_eq!(
        row.usage.duration_ms,
        Some(Durations {
            total: 81_234,
            working: 61_234,
            waiting: 20_000
        })
    );
    assert_eq!(row.usage.tool_calls, Some(14));
    assert_eq!(row.usage.changes.unwrap().files, 3);
}

#[test]
fn a_background_row_counts_only_tokens_and_cost() {
    let mut i = input(
        Some("claude-test-1"),
        Some(Billing::Metered),
        json!({
            "tokens": {"input": 1000, "output": 500},
            "tool_calls": 2,
            "context": {"used": 5, "size": 100}
        }),
    );
    i.context.turn_id = None;
    i.context.purpose = UsagePurpose::Title;
    // Even if a caller passed measurements, a title call is no turn.
    i.measured = Measured {
        timing: Some(Timing {
            total_ms: 10,
            waiting_ms: 0,
        }),
        tool_calls: Some(1),
        changes: Some(Changes::default()),
    };
    let row = finalize_turn(&estimator(), i);
    assert_eq!(row.purpose, UsagePurpose::Title);
    assert_eq!(row.usage.context, None, "not the session's latest context");
    assert_eq!(row.usage.duration_ms, None);
    assert_eq!(row.usage.tool_calls, None);
    assert_eq!(row.usage.changes, None);
    assert_eq!(row.usage.tokens.unwrap().input, Some(1000));
    assert_eq!(row.usage.cost.unwrap().source, CostSource::Estimated);
    assert_eq!(row.usage.billing, Some(Billing::Metered));
}

#[test]
fn waiting_is_capped_at_total() {
    let d = Timing {
        total_ms: 10,
        waiting_ms: 50,
    }
    .durations();
    assert_eq!(
        d,
        Durations {
            total: 10,
            working: 0,
            waiting: 10
        }
    );
    assert_eq!(Timing::between(ts(5_000), ts(1_000), 0).total_ms, 0);
}

#[test]
fn live_usage_estimates_and_leaves_measurements_out() {
    let u = live_usage(
        &estimator(),
        usage(json!({
            "tokens": {"input": 1000000, "output": 0},
            "context": {"used": 10, "size": 100},
            "duration_ms": {"total": 1, "working": 1, "waiting": 0}
        })),
        Some("gpt-test"),
        Some(Billing::Metered),
    );
    assert!(close(u.cost.unwrap().amount, 1.0));
    assert_eq!(u.duration_ms, None);
    assert_eq!(u.billing, Some(Billing::Metered));
    assert_eq!(u.context.unwrap().used, 10);
}

#[test]
fn model_resolution_is_careful() {
    let c = Catalog::from_json(TEST_CATALOG).unwrap();
    // Exact key.
    assert_eq!(
        resolve_model(&c, "openai/gpt-test"),
        Some("openai/gpt-test")
    );
    // Unique bare id across vendors.
    assert_eq!(resolve_model(&c, "gpt-test"), Some("openai/gpt-test"));
    // A provider prefix that is not a catalog vendor is stripped.
    assert_eq!(resolve_model(&c, "work/gpt-test"), Some("openai/gpt-test"));
    // A known vendor with an unknown model does not cross vendors.
    assert_eq!(resolve_model(&c, "anthropic/gpt-test"), None);
    // Ambiguous across vendors.
    assert_eq!(resolve_model(&c, "shared-model"), None);
    assert_eq!(
        resolve_model(&c, "vendor-b/shared-model"),
        Some("vendor-b/shared-model")
    );
    // No fuzzy matching.
    assert_eq!(resolve_model(&c, "gpt-test-2026"), None);
    assert_eq!(resolve_model(&c, "GPT-TEST"), None);
    assert_eq!(resolve_model(&c, ""), None);
    assert_eq!(resolve_model(&c, "work/"), None);
}

#[test]
fn bundled_catalog_estimates() {
    let est = CostEstimator::new(Arc::new(Catalog::bundled().unwrap()));
    let key = est.resolve("claude-opus-5-5").unwrap();
    assert_eq!(key, "anthropic/claude-opus-5-5");
    let tokens = TokenUsage {
        input: Some(1000),
        output: Some(1000),
        ..TokenUsage::default()
    };
    let cost: Cost = est.estimate("claude-opus-5-5", &tokens).unwrap();
    assert_eq!(cost.source, CostSource::Estimated);
    assert!(cost.amount > 0.0);
    assert!(est.context_window("claude-opus-5-5").is_some());
}

#[test]
fn a_known_billing_wins_over_unknown() {
    let est = estimator();
    // Configuration says "not known"; the driver knows.
    let row = finalize_turn(
        &est,
        input(
            None,
            Some(Billing::NotKnown),
            json!({"billing": "subscription"}),
        ),
    );
    assert_eq!(row.usage.billing, Some(Billing::Subscription));
    // The configured value wins when it is known.
    let row = finalize_turn(
        &est,
        input(
            None,
            Some(Billing::Metered),
            json!({"billing": "subscription"}),
        ),
    );
    assert_eq!(row.usage.billing, Some(Billing::Metered));
    // Unknown on both sides stays unknown, not absent.
    let row = finalize_turn(
        &est,
        input(None, Some(Billing::NotKnown), json!({"billing": "unknown"})),
    );
    assert_eq!(row.usage.billing, Some(Billing::NotKnown));
    // Live usage follows the same rule.
    let u = live_usage(
        &est,
        usage(json!({"billing": "metered"})),
        None,
        Some(Billing::NotKnown),
    );
    assert_eq!(u.billing, Some(Billing::Metered));
}

#[test]
fn an_estimate_is_never_relabelled_reported() {
    // A reported total with estimated per-model parts keeps the reported
    // total; a missing total over reported and estimated parts is estimated.
    let est = estimator();
    let reported = json!({
        "models": [
            {"model": "gpt-test", "tokens": {"input": 1000000, "output": 0},
             "cost": {"amount": 1.0, "currency": "USD", "source": "reported"}},
            {"model": "gpt-test", "tokens": {"input": 1000000, "output": 0}}
        ]
    });
    let row = finalize_turn(&est, input(None, None, reported));
    let total = row.usage.cost.unwrap();
    assert_eq!(total.source, CostSource::Estimated);
    assert!(close(total.amount, 2.0));
    // A NaN or infinite reported amount is not kept.
    let mut i = input(
        Some("gpt-test"),
        None,
        json!({"tokens": {"input": 1, "output": 1}}),
    );
    i.reported.as_mut().unwrap().cost = Some(Cost {
        amount: f64::NAN,
        currency: "USD".into(),
        source: CostSource::Reported,
    });
    let row = finalize_turn(&est, i);
    assert_eq!(row.usage.cost.unwrap().source, CostSource::Estimated);
}
