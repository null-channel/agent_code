//! Endpoint tests use recorded responses from a loopback mock.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_llm::openai_compatible::ChatCompletionsProvider;
use ac_llm::{ApiKey, LlmError, ModelProvider, ProviderConfig, ProviderKind, test_compatible};
use common::{End, Reply, serve, sse};
use serde_json::{Value, json};

fn config(base: &str) -> ProviderConfig {
    let mut cfg = common::config(
        ProviderKind::OpenAiCompatible,
        &format!("{base}/prefix/v1/"),
        None,
    );
    cfg.options.direct = Some(true);
    cfg.options.stream_usage = Some(false);
    cfg
}

fn models() -> Reply {
    Reply::json(200, r#"{"data":[{"id":"local/model"}]}"#)
}

fn chunk(delta: Value, finish_reason: &str) -> Value {
    json!({"choices":[{"index":0,"delta":delta,"finish_reason":finish_reason}]})
}

fn stream(chunks: &[Value]) -> Reply {
    let values: Vec<_> = chunks.iter().map(Value::to_string).collect();
    let events: Vec<_> = values
        .iter()
        .map(|value| ("", value.as_str()))
        .chain([("", "[DONE]")])
        .collect();
    Reply::sse(&sse(&events))
}

fn text_stream(text: &str) -> Reply {
    stream(&[chunk(json!({"content":text}), "stop")])
}

fn tool_request(arguments: &str) -> Reply {
    stream(&[chunk(
        json!({"tool_calls":[{"index":0,"id":"call_test","type":"function",
                             "function":{"name":"probe_status","arguments":arguments}}]}),
        "tool_calls",
    )])
}

#[tokio::test]
async fn discovery_only_filters_and_bounds_model_ids() {
    let mut entries = vec![
        json!({"id":"model\u{1b}[1m"}),
        json!({"id":"mock-credential"}),
        json!({"id":"a".repeat(513)}),
        json!({"id":""}),
        json!({"id":"model-000"}),
    ];
    entries.extend((0..150).map(|i| json!({"id":format!("model-{i:03}")})));
    let mock = serve(vec![Reply::json(200, &json!({"data":entries}).to_string())]).await;
    let mut cfg = config(&mock.base);
    cfg.headers
        .insert("x-api-key".to_owned(), "mock-credential".to_owned());

    let report = test_compatible(&cfg, None).await.unwrap();

    assert_eq!(report.models.len(), 100);
    assert_eq!(report.models.first().unwrap(), "model-000");
    assert_eq!(report.models.last().unwrap(), "model-099");
    assert!(!report.generation && !report.streaming && !report.tools && !report.usage);
    assert_eq!(mock.requests().len(), 1);
    assert_eq!(mock.last().uri, "/prefix/v1/models");
    assert_eq!(mock.last().method, "GET");
}

#[tokio::test]
async fn direct_model_listing_redacts_credentials_and_ignores_error_bodies() {
    let long_id = "a".repeat(512);
    let entries = json!({"data":[
        {"id":"contains-raw-bearer-key"},
        {"id":"custom-secret"},
        {"id":long_id}
    ]});
    let mock = serve(vec![
        Reply::json(200, &entries.to_string()),
        Reply::json(403, "reflected credential").ending(End::Hang),
    ])
    .await;
    let mut cfg = config(&mock.base);
    cfg.headers
        .insert("x-api-key".to_owned(), "custom-secret".to_owned());
    let provider = ChatCompletionsProvider::new(&cfg, Some(ApiKey::new("raw-bearer-key"))).unwrap();

    let list = provider.models().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, long_id);
    assert_eq!(
        mock.last().headers["authorization"],
        "Bearer raw-bearer-key"
    );

    let error = tokio::time::timeout(Duration::from_secs(2), provider.models())
        .await
        .unwrap()
        .unwrap_err();
    assert!(matches!(error, LlmError::Permission(message) if message == "HTTP 403"));
}

#[tokio::test]
async fn tool_probe_replays_the_call_and_accepts_missing_usage() {
    let mock = serve(vec![
        models(),
        tool_request(r#"{"value":"probe"}"#),
        text_stream("nullius-probe-ready"),
    ])
    .await;

    let report = test_compatible(&config(&mock.base), Some("local/model"))
        .await
        .unwrap();

    assert_eq!(report.models, ["local/model"]);
    assert!(report.generation && report.streaming && report.tools && !report.usage);
    assert_eq!(report.message, None);
    let requests = mock.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1].uri, "/prefix/v1/chat/completions");
    assert_eq!(requests[2].uri, "/prefix/v1/chat/completions");
    let first = requests[1].json();
    assert_eq!(first["model"], "local/model");
    assert_eq!(first["stream"], true);
    assert!(first.get("stream_options").is_none());
    assert_eq!(first["tools"][0]["function"]["name"], "probe_status");
    let second = requests[2].json();
    assert_eq!(second["messages"][1]["role"], "assistant");
    assert_eq!(second["messages"][1]["tool_calls"][0]["id"], "call_test");
    assert_eq!(
        second["messages"][1]["tool_calls"][0]["function"]["arguments"],
        r#"{"value":"probe"}"#
    );
    assert_eq!(second["messages"][2]["role"], "tool");
    assert_eq!(second["messages"][2]["tool_call_id"], "call_test");
    assert_eq!(second["messages"][2]["content"], "nullius-probe-ready");
}

#[tokio::test]
async fn tool_probe_rejects_malformed_calls_and_unrelated_followups() {
    for (arguments, expected_requests) in [(r#"{"value":"probe"}"#, 3), ("{", 2)] {
        let mock = serve(vec![
            models(),
            tool_request(arguments),
            text_stream("unrelated text"),
        ])
        .await;

        let report = test_compatible(&config(&mock.base), Some("local/model"))
            .await
            .unwrap();

        assert!(report.generation && report.streaming && !report.tools);
        assert!(report.message.is_some());
        assert_eq!(mock.requests().len(), expected_requests);
    }
}

#[tokio::test]
async fn streaming_text_without_tools_still_reports_generation_and_usage() {
    let mock = serve(vec![
        Reply::json(404, "reflected model list secret"),
        Reply::json(400, "reflected tool request secret"),
        stream(&[
            chunk(json!({"content":"ready"}), "stop"),
            json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":1}}),
        ]),
    ])
    .await;

    let report = test_compatible(&config(&mock.base), Some("local/model"))
        .await
        .unwrap();

    assert!(report.models.is_empty());
    assert!(report.generation && report.streaming && !report.tools && report.usage);
    let detail = report.message.unwrap();
    assert!(detail.contains("HTTP 404"));
    assert!(detail.contains("HTTP 400"));
    assert!(!detail.contains("secret"));
    assert_eq!(mock.requests().len(), 3);
    assert!(mock.last().json().get("tools").is_none());
}

#[tokio::test]
async fn plain_json_chat_is_reported_as_non_streaming() {
    let plain = Reply::json(200, r#"{"choices":[{"message":{"content":"ready"}}]}"#);
    let mock = serve(vec![models(), plain]).await;

    let report = test_compatible(&config(&mock.base), Some("local/model"))
        .await
        .unwrap();

    assert!(report.generation && !report.streaming && !report.tools);
    assert!(report.message.unwrap().contains("without streaming"));
    assert_eq!(mock.last().json()["stream"], false);
    assert_eq!(mock.last().headers["accept"], "application/json");
}

#[tokio::test]
async fn fails_without_reading_server_error_body_or_following_redirects() {
    let redirect_target = serve(vec![models()]).await;
    let mock = serve(vec![
        Reply::json(307, "private server data")
            .with_header("location", &redirect_target.base)
            .ending(End::Hang),
    ])
    .await;

    let result = tokio::time::timeout(
        Duration::from_secs(2),
        test_compatible(&config(&mock.base), None),
    )
    .await
    .unwrap();

    let error = result.unwrap_err().to_string();
    assert!(error.contains("307"));
    assert!(!error.contains("private server data"));
    assert!(redirect_target.requests().is_empty());
    assert_eq!(mock.requests().len(), 1);
}

#[tokio::test]
async fn streaming_error_does_not_expose_server_body() {
    let mock = serve(vec![
        models(),
        stream(&[json!({
            "error": {"code": "untrusted code", "message": "reflected credential"}
        })]),
        text_stream("ready"),
    ])
    .await;

    let report = test_compatible(&config(&mock.base), Some("local/model"))
        .await
        .unwrap();

    assert!(report.generation && report.streaming && !report.tools);
    let message = report.message.unwrap();
    assert!(message.contains("server reported a chat stream error"));
    assert!(!message.contains("reflected credential"));
    assert!(!message.contains("untrusted code"));
}

#[tokio::test]
async fn followup_does_not_expose_unknown_finish_reason() {
    let mock = serve(vec![
        models(),
        tool_request(r#"{"value":"probe"}"#),
        stream(&[chunk(
            json!({"content":"nullius-probe-ready"}),
            "reflected credential",
        )]),
    ])
    .await;
    let report = test_compatible(&config(&mock.base), Some("local/model"))
        .await
        .unwrap();
    assert!(report.streaming && !report.tools);
    assert!(!report.message.unwrap().contains("reflected credential"));
}

#[tokio::test]
async fn listing_rejects_oversized_responses() {
    let mock = serve(vec![Reply::json(200, &" ".repeat(1024 * 1024 + 1))]).await;
    let error = test_compatible(&config(&mock.base), None)
        .await
        .unwrap_err();
    assert!(matches!(error, LlmError::Protocol(message) if message.contains("size limit")));
}

#[tokio::test]
async fn rejects_base_url_credentials_and_unsupported_components() {
    for base in [
        "file:///tmp/fake",
        "ftp://localhost/",
        "http://user:private@localhost:9/v1",
        "http://localhost:9/v1?key=private",
        "http://localhost:9/v1#private",
    ] {
        let cfg = common::config(ProviderKind::OpenAiCompatible, base, None);
        let error = test_compatible(&cfg, None).await.unwrap_err();
        assert!(matches!(error, LlmError::Config(_)));
        assert!(!error.to_string().contains("private"));
    }
}
