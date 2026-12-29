//! Run the driver contract over actual pipes with a scripted loopback model.
use super::*;
use ac_driver_api::conformance::{Outcome, SuiteConfig, run_suite};
use ac_protocol::model::ContentBlock;
use axum::{
    Json, Router,
    routing::{get, post},
};
use serde_json::json;

fn tool(name: &str, arguments: Value) -> Value {
    json!({"tool_calls":[{
        "index":0,"type":"function","id":"call_1",
        "function":{"name":name,"arguments":arguments.to_string()}
    }]})
}

async fn reply(Json(body): Json<Value>) -> impl axum::response::IntoResponse {
    let last = body["messages"].as_array().unwrap().last().unwrap();
    // Chat Completions joins adjacent user messages after an interrupt.
    let text = last["content"]
        .as_str()
        .and_then(|s| s.lines().last())
        .unwrap_or_default();
    let delta = if last["role"] == "user" && text.contains("LONG") {
        std::future::pending().await
    } else if last["role"] == "user" && text.contains("PERMISSION") {
        tool("bash", json!({"command":"true"}))
    } else if last["role"] == "user" && text.contains("QUESTION") {
        tool(
            "question",
            json!({"questions":[{"question":"Which one?","options":[{"label":"A"},{"label":"B"}]}]}),
        )
    } else {
        json!({"content":"Hello"})
    };
    let reason = if delta.get("tool_calls").is_some() {
        "tool_calls"
    } else {
        "stop"
    };
    let event = json!({"choices":[{"index":0,"delta":delta,"finish_reason":reason}]});
    (
        [("content-type", "text/event-stream")],
        format!("data: {event}\n\ndata: [DONE]\n\n"),
    )
}

#[tokio::test]
async fn worker_conforms_over_stdio() {
    let tmp = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route(
            "/v1/models",
            get(|| async { Json(json!({"data":[{"id":"mock"}]})) }),
        )
        .route("/v1/chat/completions", post(reply));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let providers = serde_json::from_value(
        json!({"fake":{"kind":"openai_compatible","base_url":format!("http://{addr}/v1")}}),
    )
    .unwrap();
    let worker = Worker {
        catalog: Catalog::bundled().unwrap(),
        state_dir: tmp.path().join("state"),
        providers: Arc::new(RwLock::new(providers)),
        supervisor: None,
        definitions: Definitions {
            agents: Vec::new(),
            protected: None,
        },
    };
    let params: OpenParams = serde_json::from_value(json!({
        "agent_id":"native",
        "agent_settings":{"titles":false,"model":"fake/mock"},
        "cwd":tmp.path()
    }))
    .unwrap();
    let input = |text: &str| vec![ContentBlock::text(text)];
    let mut cfg = SuiteConfig::new(params, input("hello"));
    cfg.long = Some(input("LONG"));
    cfg.permission = Some(input("PERMISSION"));
    cfg.question = Some(input("QUESTION"));
    let report = run_suite(&worker, &cfg).await;
    report.assert_ok();
    assert!(
        report
            .cases
            .iter()
            .all(|case| matches!(case.outcome, Outcome::Passed)),
        "{report}"
    );
    for key in ["command", "env"] {
        let mut settings = Map::from_iter([(key.into(), json!(["an-agent-command"]))]);
        assert!(worker.host(&mut settings).is_err());
    }
}
