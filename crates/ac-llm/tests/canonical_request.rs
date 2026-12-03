//! Every provider encodes its request body canonically: object keys sorted
//! at every depth, array order untouched, so the bytes do not depend on
//! the order a caller built a value in or on `serde_json`'s feature set.
//! Stored native items and reasoning payloads are the exception: they are
//! replayed byte-for-byte.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_llm::anthropic::AnthropicProvider;
use ac_llm::openai::OpenAiProvider;
use ac_llm::openai_compatible::ChatCompletionsProvider;
use ac_llm::{
    ContentBlock, Dialect, Effort, Message, ModelRequest, NativeContent, OpaqueReasoning,
    ProviderKind, Role, ToolDefinition,
};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

const BASE: &str = "http://127.0.0.1:9";

/// An object whose members are inserted in the given order. With
/// `preserve_order` on, the map keeps that order; without it, it sorts.
fn obj(members: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in members {
        m.insert(k.to_owned(), v);
    }
    Value::Object(m)
}

/// The same tool schema, nested three deep, with keys inserted forwards or
/// backwards.
fn schema(reverse: bool) -> Value {
    let mut path = vec![
        ("type", json!("string")),
        ("description", json!("A path.")),
        ("minLength", json!(1)),
    ];
    let mut opts = vec![
        ("recursive", json!({"type": "boolean"})),
        ("depth", json!({"type": "integer"})),
    ];
    if reverse {
        path.reverse();
        opts.reverse();
    }
    let mut props = vec![
        ("path", obj(path)),
        (
            "options",
            obj(vec![("type", json!("object")), ("properties", obj(opts))]),
        ),
    ];
    if reverse {
        props.reverse();
    }
    let mut top = vec![
        ("type", json!("object")),
        ("required", json!(["path", "options"])),
        ("properties", obj(props)),
    ];
    if reverse {
        top.reverse();
    }
    obj(top)
}

fn call_input(reverse: bool) -> Value {
    let mut m = vec![
        ("pattern", json!("*.rs")),
        ("cwd", json!("src")),
        ("limit", json!(5)),
    ];
    if reverse {
        m.reverse();
    }
    obj(m)
}

fn request(model: &str, reverse: bool) -> ModelRequest {
    let mut r = ModelRequest::new(model, vec![Message::user_text("Find files.")]);
    r.system = Some("Be brief.".into());
    r.effort = Some(Effort::High);
    r.tools = vec![ToolDefinition {
        name: "find".into(),
        description: "Find files.".into(),
        input_schema: schema(reverse),
    }];
    r.messages.push(Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolCall {
            id: "c1".into(),
            name: "find".into(),
            input: call_input(reverse),
        }],
        native: None,
    });
    r.messages.push(Message::tool_result("c1", "a.rs", false));
    r
}

/// Asserts that every object in the encoded text has sorted keys, by
/// checking that re-encoding canonically is a fixed point.
fn assert_canonical(raw: &str) {
    fn canon(v: &Value) -> String {
        match v {
            Value::Object(m) => {
                let mut ks: Vec<_> = m.iter().collect();
                ks.sort_by(|a, b| a.0.cmp(b.0));
                let parts: Vec<String> = ks
                    .into_iter()
                    .map(|(k, v)| format!("{}:{}", serde_json::to_string(k).unwrap(), canon(v)))
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
            Value::Array(a) => {
                format!("[{}]", a.iter().map(canon).collect::<Vec<_>>().join(","))
            }
            s => serde_json::to_string(s).unwrap(),
        }
    }
    let v: Value = serde_json::from_str(raw).unwrap();
    assert_eq!(raw, canon(&v));
}

#[test]
fn anthropic_bytes_do_not_depend_on_insertion_order() {
    let cfg = common::config(ProviderKind::Anthropic, BASE, None);
    let p = AnthropicProvider::new(&cfg, None).unwrap();
    let a = p
        .request_body(&request("claude-opus-5-5", false))
        .unwrap()
        .0;
    let b = p.request_body(&request("claude-opus-5-5", true)).unwrap().0;
    assert_eq!(a, b);
    assert_canonical(&a);
}

#[test]
fn openai_bytes_do_not_depend_on_insertion_order() {
    let cfg = common::config(ProviderKind::OpenAi, BASE, None);
    let p = OpenAiProvider::new(&cfg, None).unwrap();
    let a = p.request_body(&request("gpt-6.2-astra", false)).unwrap();
    let b = p.request_body(&request("gpt-6.2-astra", true)).unwrap();
    assert_eq!(a, b);
    assert_canonical(&a);
    // Tool-call arguments travel as a JSON string; that string is canonical too.
    assert!(
        a.contains(r#""arguments":"{\"cwd\":\"src\",\"limit\":5,\"pattern\":\"*.rs\"}""#),
        "{a}"
    );
}

#[test]
fn chat_completions_bytes_do_not_depend_on_insertion_order() {
    let cfg = common::config(ProviderKind::OpenAiCompatible, &format!("{BASE}/v1"), None);
    let p = ChatCompletionsProvider::new(&cfg, None).unwrap();
    let a = p.request_body(&request("qwen3-coder", false)).unwrap();
    let b = p.request_body(&request("qwen3-coder", true)).unwrap();
    assert_eq!(a, b);
    assert_canonical(&a);
    assert!(
        a.contains(r#""arguments":"{\"cwd\":\"src\",\"limit\":5,\"pattern\":\"*.rs\"}""#),
        "{a}"
    );
}

/// Provider payloads with unsorted keys, odd whitespace and number forms
/// that a re-encoding would change.
const NATIVE: &str = r#"{"type":"thinking", "thinking":"hm","signature":"c2ln","n":1.50}"#;
const REASONING: &str =
    r#"{"type":"reasoning","id":"rs_1","encrypted_content":"ZW5j","summary":[]}"#;

fn raw(s: &str) -> Box<RawValue> {
    RawValue::from_string(s.to_owned()).unwrap()
}

fn with_assistant(model: &str, m: Message) -> ModelRequest {
    let mut r = ModelRequest::new(model, vec![Message::user_text("Go.")]);
    r.messages.push(m);
    r.messages.push(Message::user_text("Again."));
    r
}

#[test]
fn native_items_and_reasoning_are_replayed_verbatim() {
    // Anthropic: stored native blocks.
    let cfg = common::config(ProviderKind::Anthropic, BASE, None);
    let p = AnthropicProvider::new(&cfg, None).unwrap();
    let m = Message {
        role: Role::Assistant,
        content: vec![ContentBlock::Text { text: "x".into() }],
        native: Some(NativeContent {
            dialect: Dialect::AnthropicMessages,
            items: vec![raw(NATIVE)],
        }),
    };
    let body = p
        .request_body(&with_assistant("claude-opus-5-5", m))
        .unwrap()
        .0;
    assert!(body.contains(NATIVE), "{body}");

    // Anthropic: an opaque reasoning block without native items.
    let m = Message {
        role: Role::Assistant,
        content: vec![
            ContentBlock::Reasoning {
                text: "hm".into(),
                opaque: Some(OpaqueReasoning {
                    dialect: Dialect::AnthropicMessages,
                    payload: raw(NATIVE),
                }),
            },
            ContentBlock::Text { text: "x".into() },
        ],
        native: None,
    };
    let body = p
        .request_body(&with_assistant("claude-opus-5-5", m))
        .unwrap()
        .0;
    assert!(body.contains(NATIVE), "{body}");

    // OpenAI Responses: stored output items.
    let cfg = common::config(ProviderKind::OpenAi, BASE, None);
    let p = OpenAiProvider::new(&cfg, None).unwrap();
    let m = Message {
        role: Role::Assistant,
        content: vec![],
        native: Some(NativeContent {
            dialect: Dialect::OpenAiResponses,
            items: vec![raw(REASONING)],
        }),
    };
    let body = p.request_body(&with_assistant("gpt-6.2-astra", m)).unwrap();
    assert!(body.contains(REASONING), "{body}");

    // Chat Completions: stored native messages.
    let stored = r#"{"role":"assistant","content":"hi", "tool_calls":null}"#;
    let cfg = common::config(ProviderKind::OpenAiCompatible, &format!("{BASE}/v1"), None);
    let p = ChatCompletionsProvider::new(&cfg, None).unwrap();
    let m = Message {
        role: Role::Assistant,
        content: vec![],
        native: Some(NativeContent {
            dialect: Dialect::ChatCompletions,
            items: vec![raw(stored)],
        }),
    };
    let body = p.request_body(&with_assistant("qwen3-coder", m)).unwrap();
    assert!(body.contains(stored), "{body}");
}
