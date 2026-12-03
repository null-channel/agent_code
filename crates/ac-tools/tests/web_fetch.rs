//! The web_fetch tool against a local server on 127.0.0.1.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ac_protocol::model::ToolContent;
use ac_tools::builtin::{WebFetchConfig, WebFetchTool};
use ac_tools::{Action, ToolOutcome, ToolRegistry, ToolResult};
use axum::Router;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use common::{Policy, TestCx};
use serde_json::json;

struct Server {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
}

async fn serve() -> Server {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let app = Router::new()
        .route(
            "/html",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    "<html><head><title>T</title><style>p{}</style></head><body>\
                     <h1>Big Title</h1><p>Hello <b>world</b></p></body></html>",
                )
            }),
        )
        .route(
            "/text",
            get(|| async { ([(header::CONTENT_TYPE, "text/plain")], "plain body") }),
        )
        .route(
            "/redirect",
            get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/text")]) }),
        )
        .route(
            "/loop",
            get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/loop")]) }),
        )
        .route(
            "/big",
            get(|| async { ([(header::CONTENT_TYPE, "text/plain")], "z".repeat(100_000)) }),
        )
        .route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(20)).await;
                "late"
            }),
        )
        .route(
            "/missing",
            get(|| async { (StatusCode::NOT_FOUND, "not here").into_response() }),
        )
        .route(
            "/bin",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/octet-stream")],
                    vec![0u8, 1, 2],
                )
            }),
        )
        .layer(axum::middleware::from_fn(
            move |req: axum::extract::Request, next: axum::middleware::Next| {
                let h = h.clone();
                async move {
                    h.fetch_add(1, Ordering::SeqCst);
                    next.run(req).await
                }
            },
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Server { addr, hits }
}

fn registry() -> ToolRegistry {
    let mut r = ToolRegistry::new();
    r.register(Arc::new(WebFetchTool::new(WebFetchConfig {
        timeout: Duration::from_millis(700),
        max_bytes: 1000,
        max_redirects: 3,
        use_system_proxy: false,
    })))
    .unwrap();
    r
}

async fn fetch(cx: &TestCx, url: String) -> ToolResult {
    registry().run("web_fetch", json!({"url": url}), cx).await
}

#[tokio::test]
async fn html_is_reduced_to_text() {
    let s = serve().await;
    let cx = TestCx::new();
    let url = format!("http://{}/html", s.addr);
    let r = fetch(&cx, url.clone()).await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    let t = r.model_text();
    assert!(t.contains("Big Title"), "{t}");
    assert!(t.contains("Hello"), "{t}");
    assert!(!t.contains("<p>"), "{t}");
    let asks = cx.asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].action, Action::Fetch);
    assert_eq!(asks[0].resource, url);
}

#[tokio::test]
async fn redirects_are_followed_and_each_is_asked() {
    let s = serve().await;
    let cx = TestCx::new();
    let r = fetch(&cx, format!("http://{}/redirect", s.addr)).await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    assert!(r.model_text().contains("plain body"));
    let asks = cx.asks();
    assert_eq!(asks.len(), 2);
    assert!(asks[1].resource.ends_with("/text"));
}

#[tokio::test]
async fn too_many_redirects_fail() {
    let s = serve().await;
    let cx = TestCx::new();
    let r = fetch(&cx, format!("http://{}/loop", s.addr)).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("Too many redirects"));
}

#[tokio::test]
async fn body_is_capped() {
    let s = serve().await;
    let cx = TestCx::new();
    let r = fetch(&cx, format!("http://{}/big", s.addr)).await;
    assert_eq!(r.outcome, ToolOutcome::Success);
    let ToolContent::Text(t) = &r.content[0] else {
        panic!()
    };
    assert!(t.truncated);
    assert!(
        t.text.contains("1000 bytes, cut at the size limit"),
        "{}",
        t.text
    );
    assert!(!t.text.contains(&"z".repeat(1001)));
}

#[tokio::test]
async fn slow_server_times_out() {
    let s = serve().await;
    let cx = TestCx::new();
    let start = Instant::now();
    let r = fetch(&cx, format!("http://{}/slow", s.addr)).await;
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(r.is_error());
    assert!(r.model_text().contains("failed"), "{}", r.model_text());
}

#[tokio::test]
async fn cancel_stops_a_fetch() {
    let s = serve().await;
    let cx = Arc::new(TestCx::new());
    let cx2 = cx.clone();
    let url = format!("http://{}/slow", s.addr);
    let mut reg = ToolRegistry::new();
    reg.register(Arc::new(WebFetchTool::new(WebFetchConfig {
        timeout: Duration::from_secs(30),
        use_system_proxy: false,
        ..Default::default()
    })))
    .unwrap();
    let start = Instant::now();
    let task = tokio::spawn(async move {
        reg.run("web_fetch", json!({"url": url}), cx2.as_ref())
            .await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    cx.cancel.cancel();
    let r = task.await.unwrap();
    assert_eq!(r.outcome, ToolOutcome::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn http_errors_and_binary_bodies_are_errors() {
    let s = serve().await;
    let cx = TestCx::new();
    let r = fetch(&cx, format!("http://{}/missing", s.addr)).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("HTTP 404"));
    assert!(r.model_text().contains("not here"));
    let r = fetch(&cx, format!("http://{}/bin", s.addr)).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("not text"));
}

#[tokio::test]
async fn permission_denied_sends_no_request() {
    let s = serve().await;
    let cx = TestCx::with_policy(Policy::Deny(Action::Fetch));
    let r = fetch(&cx, format!("http://{}/text", s.addr)).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("Permission denied"));
    assert_eq!(s.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn bad_urls_are_rejected() {
    let cx = TestCx::new();
    let r = fetch(&cx, "ftp://127.0.0.1/x".to_owned()).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("Only http and https"));
    let r = fetch(&cx, "not a url".to_owned()).await;
    assert!(r.is_error());
    let r = registry().run("web_fetch", json!({}), &cx).await;
    assert!(r.is_error());
    assert!(cx.asks().is_empty());
}

// ---- private addresses (security review SEC-B-5) ----

#[tokio::test]
async fn private_hosts_are_marked_and_refused_by_the_rules() {
    let s = serve().await;
    let mut cx = TestCx::new();
    cx.refuse_private = true;
    let r = fetch(&cx, format!("http://{}/text", s.addr)).await;
    assert!(r.is_error());
    assert!(
        r.model_text().contains("Permission denied"),
        "{}",
        r.model_text()
    );
    assert_eq!(s.hits.load(Ordering::SeqCst), 0);
    for url in [
        "http://169.254.169.254/latest/meta-data/",
        "http://localhost:9/",
        "http://[::1]:9/",
        "http://0x7f000001:9/",
    ] {
        let r = fetch(&cx, url.to_owned()).await;
        assert!(r.is_error(), "{url}");
    }
    assert!(
        cx.asks().iter().all(|a| a.private_network),
        "{:?}",
        cx.asks()
    );
}

#[tokio::test]
async fn every_redirect_hop_is_marked() {
    let s = serve().await;
    let cx = TestCx::new();
    let r = fetch(&cx, format!("http://{}/redirect", s.addr)).await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    let asks = cx.asks();
    assert_eq!(asks.len(), 2);
    assert!(asks.iter().all(|a| a.private_network));
}
