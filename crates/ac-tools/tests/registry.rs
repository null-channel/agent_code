//! The registry: tool list, validation, unknown tools, panics,
//! cancellation, and the todo tool.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use ac_protocol::model::{PlanEntryStatus, ToolKind};
use ac_tools::{
    InputValidator, RegistryError, Tool, ToolContext, ToolOutcome, ToolRegistry, ToolResult,
    ToolSpec,
};
use async_trait::async_trait;
use common::TestCx;
use serde_json::{Value, json};

struct Fake {
    name: &'static str,
    behaviour: Behaviour,
}

#[derive(Clone, Copy)]
enum Behaviour {
    Panic,
    IgnoreCancel,
    Echo,
}

#[async_trait]
impl Tool for Fake {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.name.to_owned(),
            description: "test".to_owned(),
            input_schema: json!({"type": "object"}),
            kind: ToolKind::Other,
            read_only: true,
        }
    }

    async fn run(&self, input: Value, _cx: &dyn ToolContext) -> ToolResult {
        match self.behaviour {
            Behaviour::Panic => panic!("boom"),
            Behaviour::IgnoreCancel => {
                tokio::time::sleep(Duration::from_secs(60)).await;
                ToolResult::text("late")
            }
            Behaviour::Echo => ToolResult::text(input.to_string()),
        }
    }
}

fn fake(name: &'static str, behaviour: Behaviour) -> Arc<dyn Tool> {
    Arc::new(Fake { name, behaviour })
}

#[test]
fn builtins_are_listed_in_a_stable_order_with_valid_schemas() {
    let r = ToolRegistry::with_builtins();
    assert_eq!(
        r.names(),
        [
            "read",
            "write",
            "edit",
            "glob",
            "grep",
            "bash",
            "web_fetch",
            "todo"
        ]
    );
    for spec in r.specs() {
        assert!(
            InputValidator::new(&spec.input_schema).is_enforced(),
            "{} schema does not compile",
            spec.name
        );
        assert_eq!(spec.input_schema["type"], "object");
        assert!(!spec.description.is_empty());
    }
    assert_eq!(r.spec("bash").unwrap().kind, ToolKind::Execute);
    assert!(r.spec("read").unwrap().read_only);
    assert!(!r.spec("edit").unwrap().read_only);
    assert_eq!(
        r.title("bash", &json!({"command": "ls"})).as_deref(),
        Some("Run `ls`")
    );
}

#[test]
fn duplicate_names_are_rejected_and_tools_can_be_removed() {
    let mut r = ToolRegistry::with_builtins();
    let err = r.register(fake("read", Behaviour::Echo)).unwrap_err();
    assert!(matches!(err, RegistryError::DuplicateName(n) if n == "read"));
    assert!(r.remove("glob").is_some());
    assert!(r.remove("glob").is_none());
    assert!(r.get("glob").is_none());
    assert!(r.get("todo").is_some());
    assert_eq!(r.spec("todo").unwrap().name, "todo");
}

#[test]
fn register_sorted_orders_by_name_after_existing_tools() {
    let mut r = ToolRegistry::new();
    r.register(fake("first", Behaviour::Echo)).unwrap();
    let skipped = r.register_sorted(vec![
        fake("srv/zeta", Behaviour::Echo),
        fake("srv/alpha", Behaviour::Echo),
        fake("first", Behaviour::Echo),
    ]);
    assert_eq!(skipped, ["first"]);
    assert_eq!(r.names(), ["first", "srv/alpha", "srv/zeta"]);
}

#[tokio::test]
async fn unknown_tool_is_an_error_result() {
    let cx = TestCx::new();
    let r = ToolRegistry::with_builtins()
        .run("nope", json!({}), &cx)
        .await;
    assert!(r.is_error());
    assert!(r.model_text().contains("no tool named `nope`"));
}

#[tokio::test]
async fn invalid_input_never_reaches_the_tool() {
    let cx = TestCx::new();
    let r = ToolRegistry::with_builtins()
        .run("read", json!({"path": 7, "extra": true}), &cx)
        .await;
    assert!(r.is_error());
    let t = r.model_text();
    assert!(t.contains("Invalid input"), "{t}");
    assert!(t.contains("/path"), "{t}");
    assert!(cx.asks().is_empty());
    let r = ToolRegistry::with_builtins()
        .run("read", json!("not an object"), &cx)
        .await;
    assert!(r.is_error());
}

#[tokio::test]
async fn a_panicking_tool_becomes_an_error_result() {
    let cx = TestCx::new();
    let mut r = ToolRegistry::new();
    r.register(fake("panics", Behaviour::Panic)).unwrap();
    let res = r.run("panics", json!({}), &cx).await;
    assert!(res.is_error());
    assert!(res.model_text().contains("failed unexpectedly"));
}

#[tokio::test]
async fn a_tool_that_ignores_cancellation_is_dropped_after_a_grace_period() {
    let cx = Arc::new(TestCx::new());
    let mut r = ToolRegistry::new();
    r.register(fake("stubborn", Behaviour::IgnoreCancel))
        .unwrap();
    let cx2 = cx.clone();
    let start = Instant::now();
    let task = tokio::spawn(async move { r.run("stubborn", json!({}), cx2.as_ref()).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    cx.cancel.cancel();
    let res = task.await.unwrap();
    assert_eq!(res.outcome, ToolOutcome::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn an_already_cancelled_call_does_not_run() {
    let cx = TestCx::new();
    cx.cancel.cancel();
    let r = ToolRegistry::with_builtins()
        .run("bash", json!({"command": "touch ran"}), &cx)
        .await;
    assert_eq!(r.outcome, ToolOutcome::Cancelled);
    assert!(!cx.dir.path().join("ran").exists());
}

#[tokio::test]
async fn todo_returns_the_plan() {
    let cx = TestCx::new();
    let r = ToolRegistry::with_builtins()
        .run(
            "todo",
            json!({"todos": [
                {"text": "Read the code", "status": "completed"},
                {"text": "Fix the bug", "status": "in_progress"},
                {"text": "Run the tests", "status": "pending"}
            ]}),
            &cx,
        )
        .await;
    assert_eq!(r.outcome, ToolOutcome::Success);
    let plan = r.plan.as_ref().unwrap();
    assert_eq!(plan.len(), 3);
    assert_eq!(plan[1].status, PlanEntryStatus::InProgress);
    assert_eq!(plan[2].text, "Run the tests");
    assert!(r.model_text().contains("[x] Read the code"));
    assert!(r.model_text().contains("[>] Fix the bug"));
}

#[tokio::test]
async fn todo_rejects_unknown_status() {
    let cx = TestCx::new();
    let r = ToolRegistry::with_builtins()
        .run(
            "todo",
            json!({"todos": [{"text": "x", "status": "done"}]}),
            &cx,
        )
        .await;
    assert!(r.is_error());
    assert!(r.plan.is_none());
}
