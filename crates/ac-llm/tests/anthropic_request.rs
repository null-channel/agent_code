//! What the Anthropic provider sends, and what it does not.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_llm::anthropic::AnthropicProvider;
use ac_llm::{
    ApiKey, CacheHint, CacheTtl, ContentBlock, Effort, LlmError, Message, ModelRequest,
    ProviderKind, Role, ToolDefinition,
};
use serde_json::{Value, json};

fn provider() -> AnthropicProvider {
    let cfg = common::config(ProviderKind::Anthropic, "http://127.0.0.1:9", None);
    AnthropicProvider::new(&cfg, Some(ApiKey::new("sk-ant-test"))).unwrap()
}

fn tool(name: &str) -> ToolDefinition {
    ToolDefinition {
        name: name.into(),
        description: format!("The {name} tool."),
        input_schema: json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}),
    }
}

fn request() -> ModelRequest {
    let mut r = ModelRequest::new(
        "claude-opus-5-5",
        vec![Message::user_text("List the files.")],
    );
    r.system = Some("You are a coding agent.".into());
    r.tools = vec![tool("read"), tool("glob")];
    r.effort = Some(Effort::High);
    r
}

fn body(p: &AnthropicProvider, r: &ModelRequest) -> (Value, Vec<&'static str>) {
    let (b, betas) = p.request_body(r).unwrap();
    (serde_json::from_str(&b).unwrap(), betas)
}

const FORBIDDEN: &[&str] = &[
    "temperature",
    "top_p",
    "top_k",
    "budget_tokens",
    "tool_choice",
];

fn assert_forbidden_absent(raw: &str) {
    for k in FORBIDDEN {
        assert!(
            !raw.contains(&format!("\"{k}\"")),
            "request must not contain {k}: {raw}"
        );
    }
}

#[test]
fn basic_request_snapshot() {
    let p = provider();
    let (raw, betas) = p.request_body(&request()).unwrap();
    assert_forbidden_absent(&raw);
    assert_eq!(betas, vec!["server-side-fallback-2026-07-01"]);
    let v: Value = serde_json::from_str(&raw).unwrap();
    insta::assert_snapshot!(serde_json::to_string_pretty(&v).unwrap());
}

#[test]
fn always_streams_with_adaptive_thinking_and_effort() {
    let (v, _) = body(&provider(), &request());
    assert_eq!(v["stream"], true);
    assert_eq!(
        v["thinking"],
        json!({"type": "adaptive", "display": "summarized"})
    );
    assert_eq!(v["output_config"], json!({"effort": "high"}));
    assert_eq!(v["max_tokens"], 64000);
    // Keys are sorted (canonical encoding). The cache prefix order (tools,
    // system, messages) is the API's, not the JSON key order.
    let raw = provider().request_body(&request()).unwrap().0;
    let (m, s, t) = (
        raw.find("\"messages\"").unwrap(),
        raw.find("\"system\"").unwrap(),
        raw.find("\"tools\"").unwrap(),
    );
    assert!(m < s && s < t);
}

#[test]
fn tools_sorted_eager_and_cached_at_prefix_end() {
    let (v, _) = body(&provider(), &request());
    let names: Vec<&str> = v["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["glob", "read"]);
    for t in v["tools"].as_array().unwrap() {
        assert_eq!(t["eager_input_streaming"], true);
        assert!(
            t.get("cache_control").is_none(),
            "breakpoint belongs on the system block"
        );
    }
    assert_eq!(
        v["system"][0]["cache_control"],
        json!({"type": "ephemeral"})
    );
    assert_eq!(v["cache_control"], json!({"type": "ephemeral"}));
}

#[test]
fn breakpoint_moves_to_last_tool_without_system_and_respects_ttl_and_off() {
    let p = provider();
    let mut r = request();
    r.system = None;
    r.cache = CacheHint {
        enabled: true,
        ttl: CacheTtl::Long,
    };
    let (v, _) = body(&p, &r);
    assert!(v.get("system").is_none());
    assert_eq!(
        v["tools"][1]["cache_control"],
        json!({"type": "ephemeral", "ttl": "1h"})
    );
    assert_eq!(
        v["cache_control"],
        json!({"type": "ephemeral", "ttl": "1h"})
    );

    r.cache.enabled = false;
    let (raw, _) = p.request_body(&r).unwrap();
    assert!(!raw.contains("cache_control"));
}

#[test]
fn deterministic_bytes() {
    let p = provider();
    let a = p.request_body(&request()).unwrap().0;
    let mut r = request();
    r.tools.reverse();
    assert_eq!(a, p.request_body(&r).unwrap().0);
}

#[test]
fn fallback_only_for_listed_models_and_can_be_turned_off() {
    let p = provider();
    let (v, betas) = body(&p, &request());
    assert_eq!(v["fallbacks"], "default");
    assert_eq!(betas, ["server-side-fallback-2026-07-01"]);

    for model in ["claude-haiku-5-5", "claude-opus-4-8", "claude-sonnet-5"] {
        let mut r = request();
        r.model = model.into();
        let (v, betas) = body(&p, &r);
        assert!(v.get("fallbacks").is_none(), "{model}");
        assert!(betas.is_empty(), "{model}");
    }

    let mut cfg = common::config(ProviderKind::Anthropic, "http://127.0.0.1:9", None);
    cfg.options.refusal_fallback = Some(false);
    let off = AnthropicProvider::new(&cfg, None).unwrap();
    let (v, betas) = body(&off, &request());
    assert!(v.get("fallbacks").is_none());
    assert!(betas.is_empty());
}

#[test]
fn options_change_display_and_eager_streaming() {
    let mut cfg = common::config(ProviderKind::Anthropic, "http://127.0.0.1:9", None);
    cfg.options.thinking_display = Some(ac_llm::ThinkingDisplay::Omitted);
    cfg.options.eager_input_streaming = Some(false);
    let p = AnthropicProvider::new(&cfg, None).unwrap();
    let (v, _) = body(&p, &request());
    assert_eq!(v["thinking"]["display"], "omitted");
    assert!(v["tools"][0].get("eager_input_streaming").is_none());
}

#[test]
fn no_effort_means_no_output_config() {
    let mut r = request();
    r.effort = None;
    r.max_output_tokens = Some(1000);
    let (v, _) = body(&provider(), &r);
    assert!(v.get("output_config").is_none());
    assert_eq!(v["max_tokens"], 1000);
}

#[test]
fn tool_results_given_separately_go_back_in_one_user_message() {
    let assistant = Message {
        role: Role::Assistant,
        content: vec![
            ContentBlock::ToolCall {
                id: "t1".into(),
                name: "read".into(),
                input: json!({"path": "a"}),
            },
            ContentBlock::ToolCall {
                id: "t2".into(),
                name: "read".into(),
                input: json!({"path": "b"}),
            },
        ],
        native: None,
    };
    let mut r = request();
    r.messages.push(assistant);
    r.messages.push(Message::user_text("Also, hurry."));
    r.messages
        .push(Message::tool_result("t1", "contents of a", false));
    r.messages
        .push(Message::tool_result("t2", "no such file", true));
    let (v, _) = body(&provider(), &r);
    let msgs = v["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[2]["role"], "user");
    let content = msgs[2]["content"].as_array().unwrap();
    assert_eq!(content.len(), 3);
    assert_eq!(content[0]["type"], "tool_result");
    assert_eq!(content[0]["tool_use_id"], "t1");
    assert!(content[0].get("is_error").is_none());
    assert_eq!(content[1]["tool_use_id"], "t2");
    assert_eq!(content[1]["is_error"], true);
    assert_eq!(content[2], json!({"type": "text", "text": "Also, hurry."}));
    insta::assert_snapshot!(serde_json::to_string_pretty(&v["messages"]).unwrap());
}

#[test]
fn hand_written_trailing_assistant_is_refused_as_prefill() {
    let mut r = request();
    r.messages.push(Message {
        role: Role::Assistant,
        content: vec![ContentBlock::Text { text: "{".into() }],
        native: None,
    });
    let err = provider().request_body(&r).unwrap_err();
    assert!(matches!(err, LlmError::InvalidRequest(_)), "{err:?}");
}
