//! The model catalog: bundled entries, cost arithmetic, overlay and
//! download validation (against a mock on 127.0.0.1).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_llm::{Catalog, CatalogError, Usage, download_catalog};
use common::{Reply, serve};

fn usage(input: u64, output: u64, read: u64, write: u64) -> Usage {
    Usage {
        input_tokens: Some(input),
        output_tokens: Some(output),
        cache_read_tokens: Some(read),
        cache_write_tokens: Some(write),
        cache_write_long_tokens: None,
        reasoning_tokens: None,
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn bundled_catalog_is_valid_and_has_the_default_model() {
    let c = Catalog::bundled().unwrap();
    let m = c.get("anthropic/claude-opus-5-5").unwrap();
    assert_eq!(m.context_window, Some(1_000_000));
    assert_eq!(m.max_output_tokens, Some(128_000));
    let p = m.price.unwrap();
    assert_eq!(
        (
            p.input,
            p.output,
            p.cache_read,
            p.cache_write,
            p.cache_write_long
        ),
        (Some(4.0), Some(20.0), Some(0.2), Some(5.0), Some(8.0))
    );
    for (key, m) in &c.models {
        assert!(m.source.is_some(), "{key} needs a source");
    }
}

#[test]
fn cost_arithmetic() {
    let c = Catalog::bundled().unwrap();
    // 1M input at $4, 100k output at $20, 2M cache reads at $0.20, 200k
    // cache writes at $5 (5-minute).
    let est = c
        .estimate_cost(
            "anthropic/claude-opus-5-5",
            &usage(1_000_000, 100_000, 2_000_000, 200_000),
        )
        .unwrap();
    assert!(close(est.usd, 4.0 + 2.0 + 0.4 + 1.0), "{}", est.usd);
    assert_eq!(est.as_of, "2026-11-29");

    // Long-lifetime writes use their own price.
    let mut u = usage(0, 0, 0, 1_000_000);
    u.cache_write_long_tokens = Some(400_000);
    let est = c.estimate_cost("anthropic/claude-opus-5-5", &u).unwrap();
    assert!(close(est.usd, 0.6 * 5.0 + 0.4 * 8.0), "{}", est.usd);

    // Missing cache fields count as zero.
    let u = Usage {
        input_tokens: Some(1000),
        output_tokens: Some(1000),
        ..Usage::default()
    };
    let est = c.estimate_cost("anthropic/claude-sonnet-5-5", &u).unwrap();
    assert!(close(est.usd, 1000.0 * 2.0 / 1e6 + 1000.0 * 10.0 / 1e6));
}

#[test]
fn long_context_tier() {
    let c = Catalog::bundled().unwrap();
    // Haiku 5.5: prompts over 100k tokens use the higher tier.
    let small = c
        .estimate_cost("anthropic/claude-haiku-5-5", &usage(100_000, 0, 0, 0))
        .unwrap();
    assert!(close(small.usd, 0.01));
    let big = c
        .estimate_cost(
            "anthropic/claude-haiku-5-5",
            &usage(50_001, 1_000_000, 50_000, 0),
        )
        .unwrap();
    assert!(
        close(big.usd, 50_001.0 * 0.5 / 1e6 + 2.5 + 50_000.0 * 0.05 / 1e6),
        "{}",
        big.usd
    );
}

#[test]
fn summed_usage_never_uses_the_per_request_tier() {
    let c = Catalog::bundled().unwrap();
    let key = "anthropic/claude-haiku-5-5";
    // A turn of three 60k-input requests: 180k summed input crosses the
    // 100k per-request threshold although no request did.
    let summed = usage(180_000, 3_000, 0, 0);
    let base = c.estimate_cost_summed(key, &summed).unwrap();
    assert!(
        close(base.usd, 180_000.0 * 0.1 / 1e6 + 3_000.0 * 0.5 / 1e6),
        "{}",
        base.usd
    );
    assert_eq!(base.as_of, "2026-11-29");
    // The per-request function would price the whole sum at the long tier.
    let tiered = c.estimate_cost(key, &summed).unwrap();
    assert!(tiered.usd > base.usd);
    // Below the threshold the two agree.
    let small = usage(60_000, 1_000, 10, 5);
    assert_eq!(
        c.estimate_cost(key, &small),
        c.estimate_cost_summed(key, &small)
    );
    // Same "not available" rules.
    assert!(
        c.estimate_cost_summed("anthropic/claude-unknown", &small)
            .is_none()
    );
    let mut u = small;
    u.output_tokens = None;
    assert!(c.estimate_cost_summed(key, &u).is_none());
}

#[test]
fn unknown_model_or_price_gives_nothing() {
    let c = Catalog::bundled().unwrap();
    assert!(
        c.estimate_cost("anthropic/claude-unknown", &usage(1, 1, 0, 0))
            .is_none()
    );
    assert!(
        c.estimate_cost("ollama/llama3.3", &usage(1, 1, 0, 0))
            .is_none()
    );
    // Output not reported: not enough to estimate.
    let u = Usage {
        input_tokens: Some(10),
        ..Usage::default()
    };
    assert!(c.estimate_cost("anthropic/claude-opus-5-5", &u).is_none());
    // gpt-5.4-mini has no published cache-write price: fine without writes,
    // nothing with them.
    assert!(
        c.estimate_cost("openai/gpt-5.4-mini", &usage(10, 10, 10, 0))
            .is_some()
    );
    assert!(
        c.estimate_cost("openai/gpt-5.4-mini", &usage(10, 10, 10, 5))
            .is_none()
    );
}

const OVERLAY: &str = r#"{
  "schema": 1,
  "as_of": "2026-12-01",
  "models": {
    "anthropic/claude-opus-5-5": {"context_window": 1000000, "max_output_tokens": 128000,
      "price": {"input": 1.0, "output": 2.0, "cache_read": 0.1, "cache_write": 1.25}, "as_of": "2026-12-01"},
    "local/llama": {"context_window": 8192, "max_output_tokens": 2048, "price": null, "as_of": "2026-12-01"}
  }
}"#;

#[test]
fn overlay_takes_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.json");
    std::fs::write(&path, OVERLAY).unwrap();
    let c = Catalog::load_with_overlay(Some(&path)).unwrap();
    let est = c
        .estimate_cost("anthropic/claude-opus-5-5", &usage(1_000_000, 0, 0, 0))
        .unwrap();
    assert!(close(est.usd, 1.0));
    assert_eq!(est.as_of, "2026-12-01");
    assert_eq!(c.get("local/llama").unwrap().context_window, Some(8192));
    assert!(c.estimate_cost("local/llama", &usage(1, 1, 0, 0)).is_none());
    // Untouched bundled entries remain.
    assert!(c.get("anthropic/claude-sonnet-5-5").is_some());
    assert_eq!(c.as_of, "2026-12-01");
}

#[test]
fn rejects_invalid_documents() {
    let bad = [
        r#"{"schema": 2, "as_of": "2026-11-29", "models": {}}"#,
        r#"{"schema": 1, "as_of": "yesterday", "models": {}}"#,
        r#"{"schema": 1, "as_of": "2026-11-29", "models": {"nomodel": {"context_window": 1, "max_output_tokens": 1, "price": null, "as_of": "2026-11-29"}}}"#,
        r#"{"schema": 1, "as_of": "2026-11-29", "models": {"a/b": {"context_window": 1, "max_output_tokens": 1, "price": {"input": -1, "output": 1, "cache_read": null, "cache_write": null}, "as_of": "2026-11-29"}}}"#,
        r#"{"schema": 1, "as_of": "2026-11-29", "models": {"a/b": {"context_window": 0, "max_output_tokens": 1, "price": null, "as_of": "2026-11-29"}}}"#,
        r#"{"schema": 1, "as_of": "2026-11-29", "models": {"a/b": {"context_window": 1, "max_output_tokens": 1, "price": null, "as_of": "2026-11-29", "surprise": true}}}"#,
        "not json",
    ];
    for doc in bad {
        assert!(Catalog::from_json(doc).is_err(), "{doc}");
    }
}

#[tokio::test]
async fn download_validates_then_writes() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("models.json");

    let mock = serve(vec![Reply::json(200, OVERLAY)]).await;
    let url = format!("{}/catalog.json", mock.base).parse().unwrap();
    let c = download_catalog(&url, &dest).await.unwrap();
    assert!(c.get("local/llama").is_some());
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), OVERLAY);

    // A malformed catalog is rejected and the existing file is untouched.
    let mock = serve(vec![Reply::json(
        200,
        r#"{"schema": 1, "as_of": "2026-11-29", "models": {"a/b": {"price": {"input": "free"}}}}"#,
    )])
    .await;
    let url = format!("{}/catalog.json", mock.base).parse().unwrap();
    let err = download_catalog(&url, &dest).await.unwrap_err();
    assert!(matches!(err, CatalogError::Parse(_)), "{err:?}");
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), OVERLAY);
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no temporary file left behind"
    );

    let mock = serve(vec![Reply::json(404, "{}")]).await;
    let url = format!("{}/catalog.json", mock.base).parse().unwrap();
    assert!(matches!(
        download_catalog(&url, &dest).await,
        Err(CatalogError::Download(_))
    ));

    let file_url = "file:///etc/passwd".parse().unwrap();
    assert!(download_catalog(&file_url, &dest).await.is_err());
}
