//! The OpenAI Responses provider against a mock on 127.0.0.1.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_llm::openai::OpenAiProvider;
use ac_llm::{
    ApiKey, ContentBlock, Effort, LlmError, Message, ModelProvider, ModelRequest, ProviderKind,
    Role, StopReason, StreamEvent, ToolDefinition, Usage,
};
use common::{End, Reply, collect, serve, sse};
use serde_json::{Value, json};

const KEY: &str = "sk-proj-SECRET-openai-test";

fn provider(base: &str) -> OpenAiProvider {
    let cfg = common::config(ProviderKind::OpenAi, base, None);
    OpenAiProvider::new(&cfg, Some(ApiKey::new(KEY))).unwrap()
}

fn transcript(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/transcripts/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn request() -> ModelRequest {
    let mut r = ModelRequest::new(
        "gpt-6.2-astra",
        vec![Message::user_text("Weather in Paris and Oslo?")],
    );
    r.system = Some("Be brief.".into());
    r.effort = Some(Effort::Xhigh);
    r.max_output_tokens = Some(4000);
    r.tools = vec![ToolDefinition {
        name: "get_weather".into(),
        description: "Current weather.".into(),
        input_schema: json!({"type": "object", "properties": {"location": {"type": "string"}}}),
    }];
    r
}

#[test]
fn request_snapshot() {
    let raw = provider("http://127.0.0.1:9")
        .request_body(&request())
        .unwrap();
    for k in [
        "temperature",
        "top_p",
        "previous_response_id",
        "tool_choice",
    ] {
        assert!(!raw.contains(&format!("\"{k}\"")), "{k}");
    }
    let v: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(v["stream"], true);
    assert_eq!(v["store"], false);
    assert_eq!(v["include"], json!(["reasoning.encrypted_content"]));
    assert_eq!(
        v["reasoning"],
        json!({"effort": "xhigh", "summary": "auto"})
    );
    insta::assert_snapshot!(serde_json::to_string_pretty(&v).unwrap());
}

#[test]
fn no_effort_means_no_reasoning_object() {
    let mut r = request();
    r.effort = None;
    let v: Value =
        serde_json::from_str(&provider("http://127.0.0.1:9").request_body(&r).unwrap()).unwrap();
    assert!(v.get("reasoning").is_none());
}

#[tokio::test]
async fn reasoning_text_tools_usage_and_replay() {
    let mock = serve(vec![Reply::sse(&transcript("openai_reasoning_tools.sse"))]).await;
    let p = provider(&mock.base);
    let events = collect(p.stream(request()).await.unwrap()).await;
    let req = mock.last();
    assert_eq!(req.uri, "/responses");
    assert_eq!(req.headers["authorization"], format!("Bearer {KEY}"));

    assert!(events.iter().all(Result::is_ok), "{events:?}");
    let ok: Vec<StreamEvent> = events.into_iter().map(Result::unwrap).collect();
    assert_eq!(
        ok[0],
        StreamEvent::Start {
            model: Some("gpt-6.2-astra".into())
        }
    );
    let reasoning: String = ok
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ReasoningDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasoning, "**Planning** two lookups\n\nThen answer.");
    let deltas: String = ok
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ToolCallDelta { id, json } if id == "call_A" => Some(json.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, "{\"location\": \"Paris\"}");

    let Some(StreamEvent::Done { turn }) = ok.last().cloned() else {
        panic!()
    };
    assert_eq!(turn.stop_reason, StopReason::ToolUse);
    assert_eq!(
        turn.usage,
        Usage {
            input_tokens: Some(300),
            output_tokens: Some(300),
            cache_read_tokens: Some(800),
            cache_write_tokens: Some(100),
            cache_write_long_tokens: Some(0),
            reasoning_tokens: Some(120),
        }
    );
    assert_eq!(turn.tool_calls.len(), 2);
    assert_eq!(turn.tool_calls[0].input, Ok(json!({"location": "Paris"})));
    assert!(
        turn.tool_calls[1].input.is_err(),
        "malformed arguments are a per-call problem"
    );
    match &turn.message.content[0] {
        ContentBlock::Reasoning {
            text,
            opaque: Some(_),
        } => assert_eq!(text, "**Planning** two lookups\n\nThen answer."),
        other => panic!("{other:?}"),
    }

    // Replay: output items go back exactly as received, followed by the
    // function_call_output items.
    let native = turn.message.native.clone().unwrap();
    let mut next = request();
    next.messages.push(turn.message.clone());
    next.messages
        .push(Message::tool_result("call_A", "12C", false));
    next.messages.push(Message::tool_result(
        "call_B",
        "{\"INVALID_JSON\": \"...\"}",
        true,
    ));
    let body = p.request_body(&next).unwrap();
    let items: Vec<&str> = native.items.iter().map(|i| i.get()).collect();
    assert!(body.contains(&items.join(",")), "{body}");
    assert!(items[0].contains("\"encrypted_content\":\"gAAAAABencrypted==\""));
    let v: Value = serde_json::from_str(&body).unwrap();
    let input = v["input"].as_array().unwrap();
    assert_eq!(input.len(), 1 + 4 + 2);
    assert_eq!(
        input[5],
        json!({"type": "function_call_output", "call_id": "call_A", "output": "12C"})
    );
    assert_eq!(input[6]["call_id"], "call_B");
}

fn completed(status: &str, extra: &str, output_items: &[&str]) -> String {
    let mut ev: Vec<(String, String)> = vec![(
        "response.created".into(),
        r#"{"type":"response.created","response":{"id":"r","status":"in_progress","model":"gpt-6.2-sol","output":[]},"sequence_number":0}"#.into(),
    )];
    for (i, item) in output_items.iter().enumerate() {
        ev.push(("response.output_item.done".into(), format!(r#"{{"type":"response.output_item.done","output_index":{i},"item":{item},"sequence_number":{}}}"#, i + 1)));
    }
    let kind = if status == "completed" {
        "response.completed"
    } else {
        "response.incomplete"
    };
    ev.push((kind.into(), format!(r#"{{"type":"{kind}","response":{{"id":"r","status":"{status}"{extra},"model":"gpt-6.2-sol","usage":{{"input_tokens":10,"output_tokens":5,"input_tokens_details":{{"cached_tokens":0,"cache_write_tokens":0}},"output_tokens_details":{{"reasoning_tokens":0}}}}}},"sequence_number":99}}"#)));
    let pairs: Vec<(&str, &str)> = ev.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    sse(&pairs)
}

#[tokio::test]
async fn stop_reasons() {
    let text = r#"{"id":"m","type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"ok","annotations":[]}]}"#;
    let refusal = r#"{"id":"m","type":"message","status":"completed","role":"assistant","content":[{"type":"refusal","refusal":"I can't help with that."}]}"#;
    let cases = vec![
        (completed("completed", "", &[text]), StopReason::EndTurn),
        (
            completed(
                "incomplete",
                r#","incomplete_details":{"reason":"max_output_tokens"}"#,
                &[text],
            ),
            StopReason::MaxTokens,
        ),
        (
            completed(
                "incomplete",
                r#","incomplete_details":{"reason":"content_filter"}"#,
                &[],
            ),
            StopReason::Refusal {
                category: Some("content_filter".into()),
                explanation: None,
            },
        ),
        (
            completed("completed", "", &[refusal]),
            StopReason::Refusal {
                category: None,
                explanation: Some("I can't help with that.".into()),
            },
        ),
    ];
    for (body, want) in cases {
        let mock = serve(vec![Reply::sse(&body)]).await;
        let turn = provider(&mock.base)
            .stream(request())
            .await
            .unwrap()
            .final_turn()
            .await
            .unwrap();
        assert_eq!(turn.stop_reason, want);
        assert_eq!(turn.message.role, Role::Assistant);
    }
}

#[tokio::test]
async fn failed_error_and_dropped_streams() {
    let failed = sse(&[
        (
            "response.created",
            r#"{"type":"response.created","response":{"id":"r","status":"in_progress","model":"gpt-6.2-sol"},"sequence_number":0}"#,
        ),
        (
            "response.failed",
            r#"{"type":"response.failed","response":{"id":"r","status":"failed","error":{"code":"server_error","message":"The model failed to generate a response."}},"sequence_number":1}"#,
        ),
    ]);
    let err_ev = sse(&[(
        "error",
        r#"{"type":"error","code":"rate_limit_exceeded","message":"Slow down","param":null,"sequence_number":1}"#,
    )]);
    let partial = sse(&[
        (
            "response.created",
            r#"{"type":"response.created","response":{"id":"r","status":"in_progress","model":"gpt-6.2-sol"},"sequence_number":0}"#,
        ),
        (
            "response.output_text.delta",
            r#"{"type":"response.output_text.delta","item_id":"m","output_index":0,"content_index":0,"delta":"Hal","sequence_number":1}"#,
        ),
    ]);
    let cases: Vec<(Reply, common::ErrCheck)> = vec![
        (Reply::sse(&failed), |e| {
            matches!(e, LlmError::Server { .. })
        }),
        (Reply::sse(&err_ev), |e| {
            matches!(e, LlmError::RateLimited { .. })
        }),
        (Reply::sse(&partial).ending(End::Abort), |e| {
            matches!(e, LlmError::Network(_))
        }),
    ];
    for (reply, check) in cases {
        let mock = serve(vec![reply]).await;
        let events = collect(provider(&mock.base).stream(request()).await.unwrap()).await;
        let err = events.last().unwrap().as_ref().unwrap_err();
        assert!(check(err), "{err:?}");
    }
}

#[tokio::test]
async fn http_errors() {
    let cases: Vec<(Reply, common::ErrCheck)> = vec![
        (Reply::json(401, r#"{"error":{"message":"Incorrect API key provided","type":"invalid_request_error","code":"invalid_api_key"}}"#), |e| matches!(e, LlmError::Authentication(_))),
        (
            Reply::json(429, r#"{"error":{"message":"Rate limit reached","type":"rate_limit_error","code":"rate_limit_exceeded"}}"#).with_header("retry-after", "2"),
            |e| e.retry_after() == Some(Duration::from_secs(2)) && e.is_retryable(),
        ),
        (Reply::json(429, r#"{"error":{"message":"No credits","type":"insufficient_quota","code":"credit_balance_exhausted"}}"#), |e| matches!(e, LlmError::RateLimited { quota_exhausted: true, .. }) && !e.is_retryable()),
        (Reply::json(503, r#"{"error":{"message":"overloaded","type":"service_unavailable_error","code":"server_is_overloaded"}}"#), |e| matches!(e, LlmError::Overloaded { .. })),
        (Reply::json(400, r#"{"error":{"message":"Input is too long.","type":"invalid_request_error","code":"context_length_exceeded"}}"#), |e| matches!(e, LlmError::ContextTooLong(_))),
    ];
    for (reply, check) in cases {
        let mock = serve(vec![reply]).await;
        let err = provider(&mock.base).stream(request()).await.unwrap_err();
        assert!(check(&err), "{err:?}");
        assert!(!format!("{err:?}{err}").contains(KEY));
    }
}

#[tokio::test]
async fn lists_models() {
    let mock = serve(vec![Reply::json(200, r#"{"object":"list","data":[{"id":"gpt-6.2-astra","object":"model","created":1,"owned_by":"openai"}]}"#)]).await;
    let models = provider(&mock.base).models().await.unwrap();
    assert_eq!(models[0].id, "gpt-6.2-astra");
    assert_eq!(mock.last().uri, "/models");
}
