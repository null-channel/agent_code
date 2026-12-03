//! Anthropic stream parsing from recorded SSE transcripts, history replay,
//! error mapping and cancellation, all against a mock on 127.0.0.1.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_llm::anthropic::AnthropicProvider;
use ac_llm::{
    ApiKey, AssistantTurn, ContentBlock, Dialect, LlmError, Message, ModelProvider, ModelRequest,
    ProviderKind, StopReason, StreamEvent, Usage,
};
use common::{End, Reply, collect, serve, sse};
use futures::StreamExt;
use serde_json::json;

const KEY: &str = "sk-ant-api03-SECRET-test-key";

fn transcript(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/transcripts/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn provider(base: &str) -> AnthropicProvider {
    let cfg = common::config(ProviderKind::Anthropic, base, None);
    AnthropicProvider::new(&cfg, Some(ApiKey::new(KEY))).unwrap()
}

fn request() -> ModelRequest {
    ModelRequest::new("claude-opus-5-5", vec![Message::user_text("hi")])
}

async fn run(replies: Vec<Reply>) -> (Vec<Result<StreamEvent, LlmError>>, common::Mock) {
    let mock = serve(replies).await;
    let s = provider(&mock.base).stream(request()).await.unwrap();
    (collect(s).await, mock)
}

fn done(events: &[Result<StreamEvent, LlmError>]) -> AssistantTurn {
    match events.last() {
        Some(Ok(StreamEvent::Done { turn })) => turn.clone(),
        other => panic!("expected Done last, got {other:?}"),
    }
}

#[tokio::test]
async fn thinking_and_text() {
    let (events, mock) = run(vec![Reply::sse(&transcript("anthropic_thinking_text.sse"))]).await;
    let req = mock.last();
    assert_eq!(req.uri, "/v1/messages");
    assert_eq!(req.headers["x-api-key"], KEY);
    assert_eq!(req.headers["anthropic-version"], "2026-10-21");
    assert_eq!(
        req.headers["anthropic-beta"],
        "server-side-fallback-2026-07-01"
    );

    let ok: Vec<StreamEvent> = events.iter().map(|e| e.clone().unwrap()).collect();
    assert_eq!(
        ok[0],
        StreamEvent::Start {
            model: Some("claude-opus-5-5".into())
        }
    );
    let reasoning: String = ok
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ReasoningDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        reasoning,
        "I need to find the GCD of 1071 and 462.\n\n1071 = 2 × 462 + 147\n462 = 3 × 147 + 21"
    );
    let text: String = ok
        .iter()
        .filter_map(|e| match e {
            StreamEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "The GCD is 21 — “done”.");

    let turn = done(&events);
    assert_eq!(turn.stop_reason, StopReason::EndTurn);
    assert_eq!(
        turn.usage,
        Usage {
            input_tokens: Some(25),
            output_tokens: Some(42),
            cache_read_tokens: Some(1200),
            cache_write_tokens: Some(300),
            cache_write_long_tokens: Some(0),
            reasoning_tokens: Some(30),
        }
    );
    match &turn.message.content[0] {
        ContentBlock::Reasoning {
            text,
            opaque: Some(o),
        } => {
            assert!(text.starts_with("I need"));
            assert_eq!(o.dialect, Dialect::AnthropicMessages);
            let v: serde_json::Value = serde_json::from_str(o.payload.get()).unwrap();
            assert_eq!(
                v["signature"],
                "EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiMOYds"
            );
            assert_eq!(v["type"], "thinking");
        }
        other => panic!("{other:?}"),
    }
    assert!(turn.tool_calls.is_empty());
}

#[tokio::test]
async fn several_tool_calls_with_fragmented_json() {
    let (events, _) = run(vec![Reply::sse(&transcript("anthropic_tools.sse"))]).await;
    let ok: Vec<StreamEvent> = events.iter().map(|e| e.clone().unwrap()).collect();
    let starts: Vec<&StreamEvent> = ok
        .iter()
        .filter(|e| matches!(e, StreamEvent::ToolCallStart { .. }))
        .collect();
    assert_eq!(starts.len(), 2);
    let frags: String = ok
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ToolCallDelta { id, json } if id == "toolu_01A" => Some(json.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(frags, "{\"location\": \"San Francisco, CA\"}");
    let turn = done(&events);
    assert_eq!(turn.stop_reason, StopReason::ToolUse);
    assert_eq!(turn.tool_calls.len(), 2);
    assert_eq!(
        turn.tool_calls[0].input,
        Ok(json!({"location": "San Francisco, CA"}))
    );
    assert_eq!(turn.tool_calls[1].id, "toolu_01B");
    assert_eq!(
        turn.tool_calls[1].input,
        Ok(json!({"location": "Paris", "unit": "celsius"}))
    );
    assert_eq!(turn.usage.input_tokens, Some(472));
    assert_eq!(turn.usage.output_tokens, Some(89));
    assert_eq!(turn.usage.cache_read_tokens, None);
}

#[tokio::test]
async fn malformed_tool_input_is_a_per_call_problem() {
    let (events, _) = run(vec![Reply::sse(&transcript(
        "anthropic_malformed_tool.sse",
    ))])
    .await;
    assert!(
        events.iter().all(Result::is_ok),
        "stream must not fail: {events:?}"
    );
    let ends: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Ok(StreamEvent::ToolCallEnd { call }) => Some(call.clone()),
            _ => None,
        })
        .collect();
    assert!(ends[0].input.is_err());
    let turn = done(&events);
    let bad = &turn.tool_calls[0];
    let problem = bad.input.as_ref().unwrap_err();
    assert!(problem.raw.contains("say \"hi\""));
    assert_eq!(turn.tool_calls[1].input, Ok(json!({"path": "b.txt"})));
    // The error result the loop sends back.
    match problem.error_result(&bad.id) {
        ContentBlock::ToolResult {
            call_id,
            content,
            is_error,
        } => {
            assert_eq!(call_id, "toolu_bad");
            assert!(is_error);
            let ac_llm::ToolResultContent::Text { text } = &content[0] else {
                panic!()
            };
            let v: serde_json::Value = serde_json::from_str(text).unwrap();
            assert_eq!(v["INVALID_JSON"], problem.raw);
        }
        other => panic!("{other:?}"),
    }
    // The replayed block holds an object so the next request is valid.
    let native = turn.message.native.as_ref().unwrap();
    let first: serde_json::Value = serde_json::from_str(native.items[0].get()).unwrap();
    assert_eq!(first["input"], json!({}));
}

#[tokio::test]
async fn pause_turn_continues_with_the_assistant_message_last() {
    let (events, mock) = run(vec![Reply::sse(&stop_transcript("pause_turn", ""))]).await;
    let turn = done(&events);
    assert_eq!(turn.stop_reason, StopReason::PauseTurn);
    // Continue: append the assistant message as is, no extra user message.
    let mut next = request();
    next.messages.push(turn.message.clone());
    let (body, _) = provider(&mock.base).request_body(&next).unwrap();
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    let msgs = v["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[1]["role"], "assistant");
}

fn stop_transcript(reason: &str, details: &str) -> String {
    sse(&[
        (
            "message_start",
            r#"{"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"claude-opus-5-5","content":[],"stop_reason":null,"usage":{"input_tokens":3,"output_tokens":1}}}"#,
        ),
        (
            "content_block_start",
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        ),
        (
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"x"}}"#,
        ),
        (
            "content_block_stop",
            r#"{"type":"content_block_stop","index":0}"#,
        ),
        (
            "message_delta",
            &format!(
                r#"{{"type":"message_delta","delta":{{"stop_reason":"{reason}","stop_sequence":null{details}}},"usage":{{"output_tokens":5}}}}"#
            ),
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ])
}

#[tokio::test]
async fn every_stop_reason() {
    let cases = [
        ("end_turn", "", StopReason::EndTurn),
        ("tool_use", "", StopReason::ToolUse),
        ("max_tokens", "", StopReason::MaxTokens),
        ("pause_turn", "", StopReason::PauseTurn),
        (
            "model_context_window_exceeded",
            "",
            StopReason::ContextWindowExceeded,
        ),
        (
            "stop_sequence",
            "",
            StopReason::Other("stop_sequence".into()),
        ),
        (
            "refusal",
            r#","stop_details":{"type":"refusal","category":"cyber","explanation":"Declined under the cyber policy."}"#,
            StopReason::Refusal {
                category: Some("cyber".into()),
                explanation: Some("Declined under the cyber policy.".into()),
            },
        ),
        (
            "refusal",
            r#","stop_details":{"type":"refusal","category":null,"explanation":null}"#,
            StopReason::Refusal {
                category: None,
                explanation: None,
            },
        ),
        (
            "something_new",
            "",
            StopReason::Other("something_new".into()),
        ),
    ];
    for (reason, details, want) in cases {
        let (events, _) = run(vec![Reply::sse(&stop_transcript(reason, details))]).await;
        assert_eq!(done(&events).stop_reason, want, "{reason}");
    }
}

#[tokio::test]
async fn error_event_mid_stream() {
    let body = sse(&[
        (
            "message_start",
            r#"{"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"claude-opus-5-5","content":[],"stop_reason":null,"usage":{"input_tokens":3,"output_tokens":1}}}"#,
        ),
        (
            "content_block_start",
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        ),
        (
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"par"}}"#,
        ),
        (
            "error",
            r#"{"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}"#,
        ),
    ]);
    let (events, _) = run(vec![Reply::sse(&body)]).await;
    assert!(matches!(events[2], Ok(StreamEvent::TextDelta { .. })));
    let last = events.last().unwrap().as_ref().unwrap_err();
    assert!(matches!(last, LlmError::Overloaded { .. }), "{last:?}");
    assert!(last.is_retryable());
}

#[tokio::test]
async fn connection_dropped_mid_stream() {
    let full = transcript("anthropic_thinking_text.sse");
    let cut = &full[..full
        .find("event: content_block_start\ndata: {\"type\": \"content_block_start\", \"index\": 1")
        .unwrap()];
    let (events, _) = run(vec![Reply::sse(cut).ending(End::Abort)]).await;
    let last = events.last().unwrap().as_ref().unwrap_err();
    assert!(matches!(last, LlmError::Network(_)), "{last:?}");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Ok(StreamEvent::Done { .. })))
    );

    // A clean close before message_stop is also a dropped stream.
    let (events, _) = run(vec![Reply::sse(cut)]).await;
    assert!(matches!(events.last().unwrap(), Err(LlmError::Network(_))));
}

#[tokio::test]
async fn history_replay_is_byte_identical_and_results_grouped() {
    let mock = serve(vec![
        Reply::sse(&transcript("anthropic_tools.sse")),
        Reply::sse(&transcript("anthropic_thinking_text.sse")),
    ])
    .await;
    let p = provider(&mock.base);
    let turn = p
        .stream(request())
        .await
        .unwrap()
        .final_turn()
        .await
        .unwrap();
    let native = turn.message.native.clone().unwrap();
    assert_eq!(native.items.len(), 4);

    // The history survives a round trip through storage unchanged.
    let stored = serde_json::to_string(&turn.message).unwrap();
    let restored: Message = serde_json::from_str(&stored).unwrap();
    assert_eq!(restored, turn.message);

    let mut next = request();
    next.messages.push(restored);
    for call in &turn.tool_calls {
        next.messages
            .push(Message::tool_result(&call.id, "sunny", false));
    }
    let _ = p
        .stream(next.clone())
        .await
        .unwrap()
        .final_turn()
        .await
        .unwrap();
    let sent = mock.last().body;
    // The message wrapper is canonical (sorted keys); the items inside it
    // are the stored bytes.
    let expected_assistant = format!(
        "{{\"content\":[{}],\"role\":\"assistant\"}}",
        native
            .items
            .iter()
            .map(|i| i.get())
            .collect::<Vec<_>>()
            .join(",")
    );
    assert!(
        sent.contains(&expected_assistant),
        "assistant content must be replayed byte-for-byte:\n{sent}"
    );
    let v: serde_json::Value = serde_json::from_str(&sent).unwrap();
    let msgs = v["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 3);
    let results = msgs[2]["content"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["tool_use_id"], "toolu_01A");
    assert_eq!(results[1]["tool_use_id"], "toolu_01B");
    // The thinking block went back with its signature.
    assert_eq!(msgs[1]["content"][0]["signature"], "SIGtools0001");
    // A second build of the same history gives the same bytes.
    assert_eq!(p.request_body(&next).unwrap().0, sent);
}

#[tokio::test]
async fn mid_output_fallback_replays_per_reference() {
    let (events, _) = run(vec![Reply::sse(&transcript("anthropic_fallback_mid.sse"))]).await;
    assert!(events.iter().any(|e| matches!(e, Ok(StreamEvent::ModelSwitched { from: Some(f), to: Some(t) }) if f == "claude-opus-5-5" && t == "claude-opus-5")));
    let turn = done(&events);
    let kinds: Vec<String> = turn
        .message
        .native
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| {
            serde_json::from_str::<serde_json::Value>(i.get()).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    // Thinking and tool_use before the boundary are omitted; text and the
    // fallback block stay where they were.
    assert_eq!(kinds, ["text", "fallback", "thinking", "text"]);
    assert!(
        turn.tool_calls.is_empty(),
        "the declined model's tool call must not run"
    );
}

#[tokio::test]
async fn http_errors_are_typed() {
    let cases: Vec<(Reply, common::ErrCheck)> = vec![
        (
            Reply::json(
                401,
                r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
            ),
            |e| matches!(e, LlmError::Authentication(_)),
        ),
        (
            Reply::json(
                403,
                r#"{"type":"error","error":{"type":"permission_error","message":"no"}}"#,
            ),
            |e| matches!(e, LlmError::Permission(_)),
        ),
        (
            Reply::json(
                429,
                r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#,
            )
            .with_header("retry-after", "17"),
            |e| matches!(e, LlmError::RateLimited { retry_after: Some(d), quota_exhausted: false, .. } if *d == Duration::from_secs(17)),
        ),
        (
            Reply::json(
                529,
                r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
            ),
            |e| matches!(e, LlmError::Overloaded { .. }),
        ),
        (
            Reply::json(
                400,
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 1000001 tokens > 1000000 maximum"}}"#,
            ),
            |e| matches!(e, LlmError::ContextTooLong(_)),
        ),
        (
            Reply::json(
                400,
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"messages: roles must alternate"}}"#,
            ),
            |e| matches!(e, LlmError::InvalidRequest(_)),
        ),
        (
            Reply::json(
                500,
                r#"{"type":"error","error":{"type":"api_error","message":"boom"}}"#,
            ),
            |e| matches!(e, LlmError::Server { status: 500, .. }),
        ),
        (
            Reply::json(200, "").with_header("content-type", "text/event-stream"),
            |e| matches!(e, LlmError::Network(_)),
        ),
    ];
    for (reply, check) in cases {
        let mock = serve(vec![reply]).await;
        let res = provider(&mock.base).stream(request()).await;
        let err = match res {
            Err(e) => e,
            Ok(s) => s.final_turn().await.unwrap_err(),
        };
        assert!(check(&err), "{err:?}");
        assert!(!format!("{err:?} {err}").contains(KEY));
    }
}

#[tokio::test]
async fn models_come_from_the_models_api_with_pagination() {
    let page1 = r#"{"data":[{"type":"model","id":"claude-opus-5-5","display_name":"Claude Opus 5.5","max_input_tokens":1000000,"max_tokens":128000,"created_at":"2026-01-01T00:00:00Z"}],"has_more":true,"first_id":"claude-opus-5-5","last_id":"claude-opus-5-5"}"#;
    let page2 = r#"{"data":[{"type":"model","id":"claude-haiku-4-5","display_name":"Claude Haiku 4.5","max_input_tokens":200000,"max_tokens":64000,"created_at":"2025-10-01T00:00:00Z"}],"has_more":false,"first_id":"claude-haiku-4-5","last_id":"claude-haiku-4-5"}"#;
    let mock = serve(vec![Reply::json(200, page1), Reply::json(200, page2)]).await;
    let models = provider(&mock.base).models().await.unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].context_window, Some(1_000_000));
    assert_eq!(models[1].max_output_tokens, Some(64_000));
    let reqs = mock.requests();
    assert_eq!(reqs[0].uri, "/v1/models?limit=1000");
    assert_eq!(
        reqs[1].uri,
        "/v1/models?limit=1000&after_id=claude-opus-5-5"
    );
}

#[tokio::test]
async fn dropping_the_stream_cancels_the_request() {
    let head = sse(&[(
        "message_start",
        r#"{"type":"message_start","message":{"id":"m","type":"message","role":"assistant","model":"claude-opus-5-5","content":[],"stop_reason":null,"usage":{"input_tokens":3,"output_tokens":1}}}"#,
    )]);
    let mock = serve(vec![Reply::sse(&head).ending(End::Hang)]).await;
    let mut s = provider(&mock.base).stream(request()).await.unwrap();
    assert!(matches!(
        s.next().await,
        Some(Ok(StreamEvent::Start { .. }))
    ));
    let rx = mock.disconnected.lock().unwrap().take().unwrap();
    drop(s);
    tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .expect("server should see the client go away")
        .unwrap();
}
