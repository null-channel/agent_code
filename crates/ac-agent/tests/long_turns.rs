//! Compaction inside one long turn: a prompt followed by many tool calls,
//! on a small context budget.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use ac_llm::{
    AssistantTurn, ContentBlock, Dialect, Message, ModelRequest, NativeContent, OpaqueReasoning,
    Role, StopReason as LlmStop, StreamEvent, ToolCall,
};
use ac_protocol::driver::DriverEvent;
use ac_protocol::model::{ItemBody, NoticeCode, StopReason};
use common::*;
use serde_json::json;
use serde_json::value::RawValue;

const PROMPT: &str = "PROMPT-7731: read big.txt again and again, then say all done";
const STEPS: usize = 14;

/// A rough token count of the whole request, reported as its input usage
/// so the loop's estimate follows the request's real size.
fn size(req: &ModelRequest) -> u64 {
    let chars = req.system.as_deref().map_or(0, str::len)
        + serde_json::to_string(&req.tools).unwrap().len()
        + serde_json::to_string(&req.messages).unwrap().len();
    (chars as u64).div_ceil(4)
}

fn is_summary_request(req: &ModelRequest) -> bool {
    last_user_text(req).contains("Write that summary now")
}

/// An assistant message with provider reasoning (an opaque payload and
/// native items that must be replayed unchanged) and one tool call.
fn reasoning_call(step: usize) -> Message {
    let id = format!("c{step}");
    let payload =
        format!(r#"{{"type":"thinking","thinking":"step {step}","signature":"sig-{step}"}}"#);
    Message {
        role: Role::Assistant,
        content: vec![
            ContentBlock::Reasoning {
                text: format!("step {step}"),
                opaque: Some(OpaqueReasoning {
                    dialect: Dialect::AnthropicMessages,
                    payload: RawValue::from_string(payload.clone()).unwrap(),
                }),
            },
            ContentBlock::ToolCall {
                id: id.clone(),
                name: "read".into(),
                input: json!({"path": "big.txt"}),
            },
        ],
        native: Some(NativeContent {
            dialect: Dialect::AnthropicMessages,
            items: vec![
                RawValue::from_string(payload).unwrap(),
                RawValue::from_string(format!(
                    r#"{{"type":"tool_use","id":"{id}","name":"read","input":{{"path":"big.txt"}}}}"#
                ))
                .unwrap(),
            ],
        }),
    }
}

fn events_for(message: Message, stop: LlmStop, input: u64) -> Reply {
    let mut evs = vec![StreamEvent::Start { model: None }];
    let mut tool_calls = Vec::new();
    for b in &message.content {
        if let ContentBlock::ToolCall { id, name, input } = b {
            evs.push(StreamEvent::ToolCallStart {
                id: id.clone(),
                name: name.clone(),
            });
            let call = ToolCall {
                id: id.clone(),
                name: name.clone(),
                input: Ok(input.clone()),
            };
            evs.push(StreamEvent::ToolCallEnd { call: call.clone() });
            tool_calls.push(call);
        }
        if let ContentBlock::Text { text } = b {
            evs.push(StreamEvent::TextDelta { text: text.clone() });
        }
    }
    let u = usage(input, 20);
    evs.push(StreamEvent::Usage { usage: u });
    evs.push(StreamEvent::Done {
        turn: AssistantTurn {
            message,
            stop_reason: stop,
            usage: u,
            model: None,
            tool_calls,
        },
    });
    Reply::Events(evs)
}

/// The tool calls and results of a request pair up: every result answers a
/// call made earlier in the same request, and every call is answered in
/// the message right after it.
fn assert_paired(req: &ModelRequest) {
    let mut called = HashSet::new();
    for (i, m) in req.messages.iter().enumerate() {
        for b in &m.content {
            match b {
                ContentBlock::ToolCall { id, .. } => {
                    called.insert(id.clone());
                    let next = req.messages.get(i + 1);
                    if let Some(next) = next {
                        assert!(
                            next.content.iter().any(|r| matches!(r,
                                ContentBlock::ToolResult { call_id, .. } if call_id == id)),
                            "call {id} is not answered right after it"
                        );
                    }
                }
                ContentBlock::ToolResult { call_id, .. } => {
                    assert!(
                        called.contains(call_id),
                        "result for unknown call {call_id}"
                    );
                }
                _ => {}
            }
        }
    }
    assert_eq!(req.messages[0].role, Role::User);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_turn_of_tool_calls_is_compacted_and_completes() {
    // The size of a request with nothing in it yet, to set the budget.
    let probe = FakeProvider::new(|_| text("hi"));
    let bed = Bed::new(probe.clone());
    let mut s = bed.open(json!({})).await;
    s.turn("hi").await;
    s.finish().await;
    let base = size(&probe.requests()[0]);

    let sent: Arc<Mutex<HashMap<String, Message>>> = Arc::default();
    let sent2 = sent.clone();
    let mut step = 0usize;
    let mut summaries = 0usize;
    let provider = FakeProvider::new(move |req| {
        let input = size(req);
        if is_summary_request(req) {
            summaries += 1;
            return events_for(
                Message {
                    role: Role::Assistant,
                    content: vec![ContentBlock::Text {
                        text: format!("SUMMARY-{summaries}: read big.txt {step} times so far"),
                    }],
                    native: None,
                },
                LlmStop::EndTurn,
                input,
            );
        }
        step += 1;
        if step > STEPS {
            return text("all done");
        }
        let m = reasoning_call(step);
        sent2.lock().unwrap().insert(format!("c{step}"), m.clone());
        events_for(m, LlmStop::ToolUse, input)
    });
    let bed = Bed::new(provider.clone());
    bed.write("big.txt", &"0123456789abcdef\n".repeat(70));
    let settings = json!({
        "permission_mode": "full_access",
        "limits": {"context_tokens": base + 1500, "keep_recent_turns": 2}
    });
    let mut s = bed.open(settings).await;
    let events = s.turn(PROMPT).await;

    let done = completed_turn(&events);
    assert_eq!(done.stop_reason, StopReason::EndTurn, "{:?}", done.error);
    let compactions = events
        .iter()
        .filter(|e| {
            matches!(e, DriverEvent::ItemCompleted(i)
            if matches!(&i.item.body, ItemBody::Notice(n) if n.code == NoticeCode::Compaction))
        })
        .count();
    assert!(compactions >= 2, "compacted {compactions} times");

    let reqs = provider.requests();
    let main: Vec<&ModelRequest> = reqs.iter().filter(|r| !is_summary_request(r)).collect();
    assert_eq!(main.len(), STEPS + 1, "one request per step, then the end");
    let sent = sent.lock().unwrap().clone();
    for req in &main {
        assert_paired(req);
        // Assistant messages are replayed exactly as the provider sent
        // them, reasoning and native items included.
        for m in req.messages.iter().filter(|m| m.role == Role::Assistant) {
            let id = m
                .content
                .iter()
                .find_map(|b| match b {
                    ContentBlock::ToolCall { id, .. } => Some(id.clone()),
                    _ => None,
                })
                .unwrap();
            assert_eq!(m, &sent[&id], "assistant message {id} was altered");
        }
    }
    // The turn kept going in one context of bounded size.
    let last = main.last().unwrap();
    assert!(
        last.messages.len() < 2 * STEPS,
        "{} messages",
        last.messages.len()
    );
    assert!(
        size(last) <= base + 1500 + 400,
        "the last request is {} tokens",
        size(last)
    );
    // After a cut inside the turn, the summary restates the request.
    let first = &last.messages[0];
    let summary = first
        .content
        .iter()
        .find_map(|b| match b {
            ContentBlock::Text { text } => Some(text.clone()),
            _ => None,
        })
        .unwrap();
    assert!(summary.contains("SUMMARY-"), "{summary}");
    assert!(summary.contains("<current-request>"), "{summary}");
    assert!(summary.contains(PROMPT), "{summary}");
    // The summary requests extend the history they summarise, unchanged.
    for r in reqs.iter().filter(|r| is_summary_request(r)) {
        assert_eq!(r.messages.last().unwrap().role, Role::User);
        let n = r.messages.len() - 1;
        let source = main
            .iter()
            .find(|m| m.messages.len() >= n && m.messages[..n] == r.messages[..n]);
        assert!(source.is_some(), "a summary request edits the history");
    }

    // The compacted session resumes and goes on.
    let token = s.token.clone().unwrap();
    s.finish().await;
    let mut params = bed.params(json!({"permission_mode": "full_access"}));
    params.resume = Some(token);
    let mut again = bed.open_with(params).await;
    let events = again.turn("thanks").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::EndTurn);
    let last = provider.requests().pop().unwrap();
    assert!(last_user_text(&last).contains("thanks"));
    assert!(!last.messages.iter().any(|m| m.content.iter().any(|b|
        matches!(b, ContentBlock::Text { text } if text.contains(PROMPT) && !text.contains("<current-request>")))),
        "the turn's original prompt message was summarised away");
    again.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn context_too_long_mid_turn_compacts_and_goes_on() {
    // No budget is known: the provider rejects requests over a limit, and
    // each rejection forces one compaction inside the turn.
    let mut step = 0usize;
    let provider = FakeProvider::new(move |req| {
        if is_summary_request(req) {
            return text("SUMMARY: still reading");
        }
        if req.messages.len() > 9 {
            return Reply::Fail(ac_llm::LlmError::ContextTooLong("too long".into()));
        }
        step += 1;
        if step > 12 {
            return text("all done");
        }
        events_for(reasoning_call(step), LlmStop::ToolUse, 100)
    });
    let bed = Bed::new(provider.clone());
    bed.write("big.txt", "small\n");
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    let events = s.turn(PROMPT).await;
    let done = completed_turn(&events);
    assert_eq!(done.stop_reason, StopReason::EndTurn, "{:?}", done.error);
    let reqs = provider.requests();
    let summaries = reqs.iter().filter(|r| is_summary_request(r)).count();
    assert!(summaries >= 2, "{summaries} compactions");
    for r in reqs.iter().filter(|r| !is_summary_request(r)) {
        assert_paired(r);
    }
    s.finish().await;
}
