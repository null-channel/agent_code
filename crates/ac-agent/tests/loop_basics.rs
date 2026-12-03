//! The loop: multi-step tool use, parallel read-only calls, malformed input,
//! stop reasons, the request's shape, and usage with cost.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ac_llm::{ContentBlock, StopReason as LlmStop, StreamEvent, ToolCall, ToolInputProblem};
use ac_protocol::driver::DriverEvent;
use ac_protocol::model::{CostSource, ItemBody, ItemStatus, NoticeCode, StopReason};
use common::*;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn runs_a_multi_step_tool_loop() {
    let provider = FakeProvider::queue(vec![
        call(
            "c1",
            "write",
            json!({"path": "notes.txt", "content": "one\n"}),
        ),
        call("c2", "read", json!({"path": "notes.txt"})),
        text("The file says one."),
    ]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"permission_mode": "accept_edits"})).await;
    let events = s.turn("write then read").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::EndTurn);
    assert_eq!(bed.read("notes.txt").as_deref(), Some("one\n"));
    let tools = tool_items(&events);
    assert_eq!(tools.len(), 2);
    assert!(tools.iter().all(|t| t.status == ItemStatus::Completed));
    let reqs = provider.requests();
    assert_eq!(reqs.len(), 3);
    // History is append-only: each request extends the previous one.
    for w in reqs.windows(2) {
        assert_eq!(w[1].messages[..w[0].messages.len()], w[0].messages[..]);
    }
    let r = results(&reqs[2]);
    assert_eq!(r.len(), 1);
    assert!(r[0].1.contains("one"), "{r:?}");
    // The stable prefix: system prompt and tools are the same each time.
    assert_eq!(reqs[0].system, reqs[2].system);
    assert_eq!(reqs[0].tools, reqs[2].tools);
    assert!(
        reqs[0]
            .system
            .as_deref()
            .unwrap()
            .contains("Working directory")
    );
    // The date goes in the first user message, not the system prompt.
    assert!(!reqs[0].system.as_deref().unwrap().contains("Today's date"));
    assert!(last_user_text(&reqs[0]).contains("Today's date"));
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_read_only_calls_in_parallel() {
    // glob, read and grep are read-only: they run together, and their
    // results go back in one message, in call order.
    let provider = FakeProvider::queue(vec![
        calls(vec![
            ("c1", "glob", json!({"pattern": "**/*.txt"})),
            ("c2", "read", json!({"path": "a.txt"})),
            ("c3", "grep", json!({"pattern": "hello"})),
        ]),
        text("found"),
    ]);
    let bed = Bed::new(provider.clone());
    bed.write("a.txt", "hello\n");
    let mut s = bed.open(json!({})).await;
    let events = s.turn("look around").await;
    let reqs = provider.requests();
    let r = results(&reqs[1]);
    assert_eq!(
        r.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
        ["c1", "c2", "c3"],
        "all results, in call order, in one message"
    );
    assert!(r.iter().all(|x| !x.2), "{r:?}");
    // Started together: all three items start before any completes.
    let mut started = 0;
    for e in &events {
        match e {
            DriverEvent::ItemStarted(i) if matches!(i.item.body, ItemBody::ToolCall(_)) => {
                started += 1
            }
            DriverEvent::ItemCompleted(i) if matches!(i.item.body, ItemBody::ToolCall(_)) => break,
            _ => {}
        }
    }
    assert_eq!(started, 3);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_that_may_change_things_run_one_after_another() {
    let provider = FakeProvider::queue(vec![
        calls(vec![
            ("c1", "bash", json!({"command": "sleep 0.3"})),
            ("c2", "bash", json!({"command": "sleep 0.3"})),
        ]),
        text("ok"),
    ]);
    let bed = Bed::new(provider);
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    let t = Instant::now();
    s.turn("sleep twice").await;
    assert!(
        t.elapsed() >= Duration::from_millis(600),
        "{:?}",
        t.elapsed()
    );
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_input_goes_back_as_an_error_result() {
    let bad = ToolCall {
        id: "c1".into(),
        name: "read".into(),
        input: Err(ToolInputProblem {
            raw: "{\"path\": ".into(),
            message: "EOF".into(),
        }),
    };
    let bad_turn = ac_llm::AssistantTurn {
        message: ac_llm::Message {
            role: ac_llm::Role::Assistant,
            content: vec![ContentBlock::ToolCall {
                id: "c1".into(),
                name: "read".into(),
                input: json!({}),
            }],
            native: None,
        },
        stop_reason: LlmStop::ToolUse,
        usage: usage(10, 10),
        model: None,
        tool_calls: vec![bad],
    };
    let provider = FakeProvider::queue(vec![
        Reply::Events(vec![StreamEvent::Done { turn: bad_turn }]),
        // Valid JSON that breaks the schema: also an error result.
        call("c2", "read", json!({"file": 3})),
        call("c3", "no_such_tool", json!({})),
        text("sorry"),
    ]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    let events = s.turn("read").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::EndTurn);
    let reqs = provider.requests();
    let r = results(&reqs[1]);
    assert!(r[0].2 && r[0].1.contains("INVALID_JSON"), "{r:?}");
    let r = results(&reqs[2]);
    assert!(r[0].2 && r[0].1.contains("schema"), "{r:?}");
    let r = results(&reqs[3]);
    assert!(r[0].2 && r[0].1.contains("no tool named"), "{r:?}");
    let failed = tool_items(&events)
        .iter()
        .filter(|t| t.status == ItemStatus::Failed)
        .count();
    assert_eq!(failed, 3);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refusal_ends_the_turn_without_running_tools() {
    let provider = FakeProvider::queue(vec![reply(
        Some("I can't"),
        vec![("c1", "write", json!({"path": "x.txt", "content": "x"}))],
        LlmStop::Refusal {
            category: Some("cyber".into()),
            explanation: None,
        },
        usage(5, 5),
    )]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    let events = s.turn("do it").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::Refusal);
    assert!(bed.read("x.txt").is_none());
    assert!(
        events
            .iter()
            .any(|e| matches!(e, DriverEvent::ItemCompleted(i)
        if matches!(&i.item.body, ItemBody::Notice(n) if n.text.contains("cyber"))))
    );
    // The next turn's history answers the unrun call, so it stays valid.
    s.turn("again").await;
    let reqs = provider.requests();
    let last = reqs.last().unwrap();
    let has_result = last.messages.iter().any(|m| {
        m.content.iter().any(|b| matches!(b, ContentBlock::ToolResult { call_id, is_error: true, .. } if call_id == "c1"))
    });
    assert!(has_result);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_turn_continues_without_a_new_message() {
    let provider = FakeProvider::queue(vec![
        reply(Some("part one"), vec![], LlmStop::PauseTurn, usage(5, 5)),
        text("part two"),
    ]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    let events = s.turn("long answer").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::EndTurn);
    let reqs = provider.requests();
    assert_eq!(reqs.len(), 2);
    // The second request is the first plus the paused assistant message.
    assert_eq!(reqs[1].messages.len(), reqs[0].messages.len() + 1);
    assert_eq!(
        reqs[1].messages.last().unwrap().role,
        ac_llm::Role::Assistant
    );
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn max_tokens_stops_or_retries_calls() {
    let provider = FakeProvider::queue(vec![
        // Cut off in a tool call: the call is not run, the loop goes on.
        reply(
            None,
            vec![("c1", "write", json!({"path": "x.txt", "content": "par"}))],
            LlmStop::MaxTokens,
            usage(5, 5),
        ),
        // Cut off in text: the turn ends with `other`.
        reply(Some("and then"), vec![], LlmStop::MaxTokens, usage(5, 5)),
    ]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    let events = s.turn("write").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::Other);
    assert!(bed.read("x.txt").is_none());
    let r = results(&provider.requests()[1]);
    assert!(r[0].2 && r[0].1.contains("output token limit"), "{r:?}");
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn model_call_limit_ends_with_max_turns() {
    let n = Arc::new(Mutex::new(0));
    let n2 = n.clone();
    let provider = FakeProvider::new(move |_| {
        *n2.lock().unwrap() += 1;
        call("c", "glob", json!({"pattern": "*"}))
    });
    let bed = Bed::new(provider);
    let mut s = bed.open(json!({"limits": {"max_model_calls": 3}})).await;
    let events = s.turn("loop forever").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::MaxTurns);
    assert_eq!(*n.lock().unwrap(), 3);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn retries_retryable_failures_with_a_notice() {
    let provider = FakeProvider::queue(vec![
        Reply::Fail(ac_llm::LlmError::Overloaded {
            message: "busy".into(),
            retry_after: Some(Duration::from_millis(10)),
        }),
        text("ok"),
    ]);
    let bed = Bed::new(provider);
    let mut s = bed.open(json!({})).await;
    let events = s.turn("hi").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::EndTurn);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, DriverEvent::ItemCompleted(i)
        if matches!(&i.item.body, ItemBody::Notice(n) if n.code == NoticeCode::Retry)))
    );
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn fatal_provider_errors_fail_the_turn() {
    let provider = FakeProvider::queue(vec![Reply::Fail(ac_llm::LlmError::Authentication(
        "bad key".into(),
    ))]);
    let bed = Bed::new(provider);
    let mut s = bed.open(json!({})).await;
    let events = s.turn("hi").await;
    let done = completed_turn(&events);
    assert_eq!(done.stop_reason, StopReason::Error);
    assert!(done.error.as_deref().unwrap().contains("bad key"));
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_usage_per_model_with_estimated_cost() {
    // claude-opus-5-5 in the bundled catalog: $4 in, $20 out per million.
    let provider = FakeProvider::queue(vec![
        call("c1", "glob", json!({"pattern": "*"})),
        reply(
            Some("done"),
            vec![],
            LlmStop::EndTurn,
            usage(2_000_000, 100_000),
        ),
    ]);
    let bed = Bed::new(provider);
    let mut s = bed.open(json!({})).await;
    let events = s.turn("count").await;
    let u = completed_turn(&events).usage.clone().unwrap();
    let tokens = u.tokens.unwrap();
    assert_eq!(tokens.input, Some(2_000_100));
    assert_eq!(tokens.output, Some(100_010));
    let cat = ac_llm::Catalog::bundled().unwrap();
    let price = cat.get("anthropic/claude-opus-5-5").unwrap().price.unwrap();
    let expected = (100.0 * price.input.unwrap()
        + 10.0 * price.output.unwrap()
        + 2_000_000.0 * price.input.unwrap()
        + 100_000.0 * price.output.unwrap())
        / 1_000_000.0;
    let cost = u.cost.unwrap();
    assert!(
        (cost.amount - expected).abs() < 1e-9,
        "{} vs {expected}",
        cost.amount
    );
    assert_eq!(cost.source, CostSource::Estimated);
    assert_eq!(u.models.len(), 1);
    assert_eq!(u.models[0].model, MODEL);
    assert_eq!(u.tool_calls, Some(1));
    let ctx = u.context.unwrap();
    assert_eq!((ctx.used, ctx.size), (2_100_000, 200_000));
    // Running totals were reported along the way.
    assert!(
        events
            .iter()
            .filter(|e| matches!(e, DriverEvent::Usage(_)))
            .count()
            >= 2
    );
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_prices_report_no_cost() {
    let provider = FakeProvider::queue(vec![text("hi")]);
    let bed = Bed::new(provider);
    let mut params = bed.params(json!({}));
    params.config.model = Some("fake/small".into());
    let mut s = bed.open_with(params).await;
    let events = s.turn("hi").await;
    let u = completed_turn(&events).usage.clone().unwrap();
    assert!(u.tokens.is_some());
    assert!(u.cost.is_none());
    assert!(u.models[0].cost.is_none());
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn streams_reasoning_and_text_as_items() {
    let turn = ac_llm::AssistantTurn {
        message: ac_llm::Message {
            role: ac_llm::Role::Assistant,
            content: vec![
                ContentBlock::Reasoning {
                    text: "thinking".into(),
                    opaque: None,
                },
                ContentBlock::Text {
                    text: "answer".into(),
                },
            ],
            native: None,
        },
        stop_reason: LlmStop::EndTurn,
        usage: usage(1, 1),
        model: None,
        tool_calls: vec![],
    };
    let provider = FakeProvider::queue(vec![Reply::Events(vec![
        StreamEvent::ReasoningDelta {
            text: "think".into(),
        },
        StreamEvent::ReasoningDelta { text: "ing".into() },
        StreamEvent::TextDelta { text: "ans".into() },
        StreamEvent::TextDelta { text: "wer".into() },
        StreamEvent::Done { turn },
    ])]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"effort": "high"})).await;
    let events = s.turn("think").await;
    let bodies: Vec<ItemBody> = events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::ItemCompleted(i) => Some(i.item.body.clone()),
            _ => None,
        })
        .collect();
    assert!(matches!(&bodies[0], ItemBody::Reasoning(r) if r.text == "thinking" && r.summarized));
    assert!(matches!(&bodies[1], ItemBody::AgentMessage(m) if m.text == "answer"));
    assert_eq!(provider.requests()[0].effort, Some(ac_llm::Effort::High));
    // The assistant message is appended exactly as the provider gave it.
    s.turn("again").await;
    let reqs = provider.requests();
    assert_eq!(reqs[1].messages[1].content.len(), 2);
    s.finish().await;
}
