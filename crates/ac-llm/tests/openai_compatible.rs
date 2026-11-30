//! The Chat Completions provider and the variations compatible servers
//! have, against a mock on 127.0.0.1.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_llm::openai_compatible::ChatCompletionsProvider;
use ac_llm::{
    ContentBlock, Effort, LlmError, Message, ModelProvider, ModelRequest, ProviderKind, StopReason,
    StreamEvent, ToolDefinition,
};
use common::{End, Reply, collect, serve};
use serde_json::{Value, json};

fn provider(base: &str) -> ChatCompletionsProvider {
    let cfg = common::config(ProviderKind::OpenAiCompatible, &format!("{base}/v1"), None);
    ChatCompletionsProvider::new(&cfg, None).unwrap()
}

fn request() -> ModelRequest {
    let mut r = ModelRequest::new("qwen3-coder", vec![Message::user_text("List files")]);
    r.system = Some("You are terse.".into());
    r.tools = vec![ToolDefinition {
        name: "glob".into(),
        description: "Find files.".into(),
        input_schema: json!({"type": "object", "properties": {"pattern": {"type": "string"}}}),
    }];
    r
}

/// Build a chunk stream from JSON chunk bodies, optionally ending with
/// `[DONE]`.
fn chunks(bodies: &[&str], done: bool) -> String {
    let mut s = String::new();
    for b in bodies {
        s.push_str(&format!("data: {b}\n\n"));
    }
    if done {
        s.push_str("data: [DONE]\n\n");
    }
    s
}

#[test]
fn requires_base_url() {
    let mut cfg = common::config(ProviderKind::OpenAiCompatible, "http://127.0.0.1:9", None);
    cfg.base_url = None;
    assert!(matches!(
        ChatCompletionsProvider::new(&cfg, None),
        Err(LlmError::Config(_))
    ));
}

#[test]
fn request_snapshot() {
    let mut r = request();
    r.effort = Some(Effort::Low);
    r.max_output_tokens = Some(2048);
    r.messages.push(Message {
        role: ac_llm::Role::Assistant,
        content: vec![ContentBlock::ToolCall {
            id: "c1".into(),
            name: "glob".into(),
            input: json!({"pattern": "*.rs"}),
        }],
        native: None,
    });
    r.messages.push(Message::user_text("and quickly"));
    r.messages
        .push(Message::tool_result("c1", "a.rs\nb.rs", false));
    let raw = provider("http://127.0.0.1:9").request_body(&r).unwrap();
    assert!(!raw.contains("\"temperature\"") && !raw.contains("\"tool_choice\""));
    let v: Value = serde_json::from_str(&raw).unwrap();
    let roles: Vec<&str> = v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    assert_eq!(
        roles,
        ["system", "user", "assistant", "tool", "user"],
        "tool result must follow the assistant message"
    );
    insta::assert_snapshot!(serde_json::to_string_pretty(&v).unwrap());
}

#[tokio::test]
async fn fragmented_parallel_tool_calls_with_final_usage_chunk() {
    // vLLM / OpenAI style: ids on the first fragment, usage in a last chunk
    // with empty choices.
    let body = chunks(
        &[
            r#"{"id":"c","object":"chat.completion.chunk","model":"qwen3-coder","choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}],"usage":null}"#,
            r#"{"id":"c","object":"chat.completion.chunk","model":"qwen3-coder","choices":[{"index":0,"delta":{"reasoning_content":"Need two globs."},"finish_reason":null}],"usage":null}"#,
            r#"{"id":"c","object":"chat.completion.chunk","model":"qwen3-coder","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"glob","arguments":""}}]},"finish_reason":null}],"usage":null}"#,
            r#"{"id":"c","object":"chat.completion.chunk","model":"qwen3-coder","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"pattern\":"}}]},"finish_reason":null}],"usage":null}"#,
            r#"{"id":"c","object":"chat.completion.chunk","model":"qwen3-coder","choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"id":"call_2","type":"function","function":{"name":"glob","arguments":"{\"pattern\": \"*.md\"}"}}]},"finish_reason":null}],"usage":null}"#,
            r#"{"id":"c","object":"chat.completion.chunk","model":"qwen3-coder","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":" \"*.rs\"}"}}]},"finish_reason":null}],"usage":null}"#,
            r#"{"id":"c","object":"chat.completion.chunk","model":"qwen3-coder","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":null}"#,
            r#"{"id":"c","object":"chat.completion.chunk","model":"qwen3-coder","choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20,"total_tokens":120,"prompt_tokens_details":{"cached_tokens":64},"completion_tokens_details":{"reasoning_tokens":5}}}"#,
        ],
        true,
    );
    let mock = serve(vec![Reply::sse(&body)]).await;
    let p = provider(&mock.base);
    let events = collect(p.stream(request()).await.unwrap()).await;
    assert_eq!(mock.last().uri, "/v1/chat/completions");
    assert!(
        !mock.last().headers.contains_key("authorization"),
        "no key configured, no auth header"
    );
    let ok: Vec<StreamEvent> = events.into_iter().map(Result::unwrap).collect();
    assert!(
        ok.iter().any(
            |e| matches!(e, StreamEvent::ReasoningDelta { text } if text == "Need two globs.")
        )
    );
    let Some(StreamEvent::Done { turn }) = ok.last().cloned() else {
        panic!()
    };
    assert_eq!(turn.stop_reason, StopReason::ToolUse);
    assert_eq!(turn.tool_calls[0].id, "call_1");
    assert_eq!(turn.tool_calls[0].input, Ok(json!({"pattern": "*.rs"})));
    assert_eq!(turn.tool_calls[1].input, Ok(json!({"pattern": "*.md"})));
    assert_eq!(turn.usage.input_tokens, Some(36));
    assert_eq!(turn.usage.cache_read_tokens, Some(64));
    assert_eq!(turn.usage.output_tokens, Some(20));
    assert_eq!(turn.usage.reasoning_tokens, Some(5));

    // Replay: the assistant message goes back as received; results grouped.
    let native = turn.message.native.clone().unwrap();
    let mut next = request();
    next.messages.push(turn.message.clone());
    next.messages
        .push(Message::tool_result("call_2", "README.md", false));
    next.messages
        .push(Message::tool_result("call_1", "lib.rs", false));
    let body = p.request_body(&next).unwrap();
    assert!(body.contains(native.items[0].get()));
    let v: Value = serde_json::from_str(&body).unwrap();
    let msgs = v["messages"].as_array().unwrap();
    assert_eq!(
        msgs[2]["tool_calls"][0]["function"]["arguments"],
        "{\"pattern\": \"*.rs\"}"
    );
    assert_eq!(msgs[3]["role"], "tool");
    assert_eq!(msgs[4]["role"], "tool");
    assert!(msgs[2].get("reasoning_content").is_none());
}

#[tokio::test]
async fn ollama_style_whole_arguments_no_ids_no_usage_no_done() {
    let body = chunks(
        &[
            r#"{"id":"c","object":"chat.completion.chunk","model":"llama3.3","choices":[{"index":0,"delta":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"glob","arguments":{"pattern":"src/**"}}}]},"finish_reason":null}]}"#,
            r#"{"id":"c","object":"chat.completion.chunk","model":"llama3.3","choices":[{"index":0,"delta":{"content":""},"finish_reason":"stop"}]}"#,
        ],
        false,
    );
    let mock = serve(vec![Reply::sse(&body)]).await;
    let turn = provider(&mock.base)
        .stream(request())
        .await
        .unwrap()
        .final_turn()
        .await
        .unwrap();
    assert_eq!(
        turn.stop_reason,
        StopReason::ToolUse,
        "tool calls win over finish_reason stop"
    );
    assert_eq!(turn.tool_calls[0].id, "call_0");
    assert_eq!(turn.tool_calls[0].input, Ok(json!({"pattern": "src/**"})));
    assert_eq!(turn.usage, ac_llm::Usage::default());
}

#[tokio::test]
async fn text_finish_reasons_and_malformed_arguments() {
    let text = |reason: &str| {
        chunks(
            &[
                r#"{"choices":[{"index":0,"delta":{"content":"Hello"},"finish_reason":null}]}"#,
                &format!(
                    r#"{{"choices":[{{"index":0,"delta":{{}},"finish_reason":"{reason}"}}],"usage":{{"prompt_tokens":3,"completion_tokens":1,"total_tokens":4}}}}"#
                ),
            ],
            true,
        )
    };
    let cases = [
        (text("stop"), StopReason::EndTurn),
        (text("length"), StopReason::MaxTokens),
        (
            text("content_filter"),
            StopReason::Refusal {
                category: Some("content_filter".into()),
                explanation: None,
            },
        ),
        (text("weird"), StopReason::Other("weird".into())),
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
        assert_eq!(
            turn.message.content,
            vec![ContentBlock::Text {
                text: "Hello".into()
            }]
        );
    }

    let bad = chunks(
        &[
            r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"x","function":{"name":"glob","arguments":"{\"pattern\": "}}]},"finish_reason":"tool_calls"}]}"#,
        ],
        true,
    );
    let mock = serve(vec![Reply::sse(&bad)]).await;
    let events = collect(provider(&mock.base).stream(request()).await.unwrap()).await;
    assert!(events.iter().all(Result::is_ok));
    let Some(Ok(StreamEvent::Done { turn })) = events.last() else {
        panic!()
    };
    assert!(turn.tool_calls[0].input.is_err());
}

#[tokio::test]
async fn mid_stream_error_and_drop() {
    let err = chunks(
        &[
            r#"{"choices":[{"index":0,"delta":{"content":"Hi"},"finish_reason":null}]}"#,
            r#"{"error":{"message":"Provider returned error","code":502}}"#,
        ],
        false,
    );
    let mock = serve(vec![Reply::sse(&err)]).await;
    let events = collect(provider(&mock.base).stream(request()).await.unwrap()).await;
    assert!(
        matches!(events.last().unwrap(), Err(LlmError::Server { .. })),
        "{events:?}"
    );

    let partial = chunks(
        &[r#"{"choices":[{"index":0,"delta":{"content":"Hi"},"finish_reason":null}]}"#],
        false,
    );
    for end in [End::Abort, End::Close] {
        let mock = serve(vec![Reply::sse(&partial).ending(end)]).await;
        let events = collect(provider(&mock.base).stream(request()).await.unwrap()).await;
        assert!(
            matches!(events.last().unwrap(), Err(LlmError::Network(_))),
            "{end:?}: {events:?}"
        );
    }
}

#[tokio::test]
async fn usage_can_be_turned_off() {
    let mut cfg = common::config(
        ProviderKind::OpenAiCompatible,
        "http://127.0.0.1:9/v1",
        None,
    );
    cfg.options.stream_usage = Some(false);
    let p = ChatCompletionsProvider::new(&cfg, None).unwrap();
    let v: Value = serde_json::from_str(&p.request_body(&request()).unwrap()).unwrap();
    assert!(v.get("stream_options").is_none());
    let models = serve(vec![Reply::json(
        200,
        r#"{"object":"list","data":[{"id":"llama3.3","object":"model"}]}"#,
    )])
    .await;
    let list = provider(&models.base).models().await.unwrap();
    assert_eq!(list[0].id, "llama3.3");
    assert_eq!(models.last().uri, "/v1/models");
}
