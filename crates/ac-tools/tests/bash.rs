//! The bash tool: output, exit codes, streaming, timeouts, cancellation of
//! the whole process group, output caps and permission.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use ac_protocol::model::{ToolContent, ToolTerminal};
use ac_tools::builtin::{BashConfig, BashTool};
use ac_tools::{Action, ToolOutcome, ToolRegistry, ToolResult};
use common::{Policy, TestCx};
use serde_json::json;

async fn bash(cx: &TestCx, input: serde_json::Value) -> ToolResult {
    ToolRegistry::with_builtins().run("bash", input, cx).await
}

fn terminal(r: &ToolResult) -> &ToolTerminal {
    match &r.content[0] {
        ToolContent::Terminal(t) => t,
        other => panic!("expected a terminal block, got {other:?}"),
    }
}

/// True while `pid` is a live (not zombie) process.
fn is_alive(pid: i32) -> bool {
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => false,
            Ok(stat) => {
                // The state follows the parenthesised command name.
                let state = stat.rsplit(')').next().unwrap_or("").trim_start();
                !state.starts_with('Z') && !state.starts_with('X')
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

async fn wait_dead(pid: i32) -> bool {
    for _ in 0..50 {
        if !is_alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

fn read_pid(cx: &TestCx, name: &str) -> i32 {
    cx.read(name).trim().parse().unwrap()
}

#[tokio::test]
async fn runs_and_streams_output() {
    let cx = TestCx::new();
    let r = bash(&cx, json!({"command": "echo hello; echo oops >&2; pwd"})).await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    let t = terminal(&r);
    assert_eq!(t.exit_code, Some(0));
    assert!(t.output.contains("hello\n"));
    assert!(t.output.contains("oops\n"));
    assert!(
        t.output.contains(cx.root().to_str().unwrap()),
        "{}",
        t.output
    );
    assert!(!t.truncated);
    assert_eq!(t.command, "echo hello; echo oops >&2; pwd");
    assert!(cx.streamed().contains("hello"));
    assert!(r.model_text().ends_with("[exit code 0]"));
    let asks = cx.asks();
    assert_eq!(asks[0].action, Action::Execute);
    assert_eq!(asks[0].resource, "echo hello; echo oops >&2; pwd");
}

#[tokio::test]
async fn nonzero_exit_is_an_error_result() {
    let cx = TestCx::new();
    let r = bash(&cx, json!({"command": "echo partial; exit 3"})).await;
    assert_eq!(r.outcome, ToolOutcome::Error);
    assert_eq!(terminal(&r).exit_code, Some(3));
    assert!(r.model_text().contains("partial\n[exit code 3]"));
}

#[tokio::test]
async fn timeout_kills_the_process_group() {
    let cx = TestCx::new();
    let start = Instant::now();
    let r = bash(
        &cx,
        json!({"command": "sleep 30 & echo $! > child.pid; sleep 30", "timeout_ms": 300}),
    )
    .await;
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(r.outcome, ToolOutcome::Error);
    assert!(r.model_text().contains("timed out"), "{}", r.model_text());
    assert_eq!(terminal(&r).exit_code, None);
    let pid = read_pid(&cx, "child.pid");
    assert!(wait_dead(pid).await, "background child {pid} survived");
}

#[tokio::test]
async fn cancel_kills_the_command_and_its_children() {
    let cx = Arc::new(TestCx::new());
    let cx2 = cx.clone();
    let start = Instant::now();
    let task = tokio::spawn(async move {
        ToolRegistry::with_builtins()
            .run(
                "bash",
                json!({"command": "sh -c 'sleep 30 & echo $! > grandchild.pid; wait' & echo $! > child.pid; echo started; wait"}),
                cx2.as_ref(),
            )
            .await
    });
    // Wait for both pid files to appear.
    for _ in 0..100 {
        if cx.dir.path().join("grandchild.pid").exists() && cx.dir.path().join("child.pid").exists()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    cx.cancel.cancel();
    let r = task.await.unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(r.outcome, ToolOutcome::Cancelled);
    assert!(r.model_text().contains("cancelled"));
    assert!(terminal(&r).output.contains("started"));
    for name in ["child.pid", "grandchild.pid"] {
        let pid = read_pid(&cx, name);
        assert!(wait_dead(pid).await, "{name} {pid} survived the cancel");
    }
}

#[tokio::test]
async fn background_children_do_not_outlive_the_call() {
    let cx = TestCx::new();
    let start = Instant::now();
    let r = bash(
        &cx,
        json!({"command": "sleep 30 & echo $! > bg.pid; echo done"}),
    )
    .await;
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(r.outcome, ToolOutcome::Success);
    let pid = read_pid(&cx, "bg.pid");
    assert!(wait_dead(pid).await);
}

#[tokio::test]
async fn large_output_is_capped_head_and_tail() {
    let cx = TestCx::new();
    let mut reg = ToolRegistry::new();
    reg.register(Arc::new(BashTool::new(BashConfig {
        max_output_bytes: 1000,
        ..Default::default()
    })))
    .unwrap();
    let r = reg
        .run(
            "bash",
            json!({"command": "echo FIRST; seq 1 200000; echo LAST"}),
            &cx,
        )
        .await;
    assert_eq!(r.outcome, ToolOutcome::Success);
    let t = terminal(&r);
    assert!(t.truncated);
    assert!(t.output.len() < 1100);
    assert!(t.output.starts_with("FIRST\n1\n2\n"));
    assert!(t.output.ends_with("200000\nLAST\n"));
    assert!(t.output.contains("bytes omitted"));
    // Everything was streamed even though only head and tail are kept.
    assert!(cx.streamed().len() > 1_000_000);
}

#[tokio::test]
async fn permission_denied_runs_nothing() {
    let cx = TestCx::with_policy(Policy::Deny(Action::Execute));
    let r = bash(&cx, json!({"command": "touch ran"})).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("Permission denied"));
    assert!(!cx.dir.path().join("ran").exists());
}

#[tokio::test]
async fn invalid_input_is_an_error_result() {
    let cx = TestCx::new();
    let r = bash(&cx, json!({"cmd": "ls"})).await;
    assert!(r.is_error());
    let t = r.model_text();
    assert!(t.contains("Invalid input"), "{t}");
    assert!(t.contains("command"), "{t}");
    let r = bash(&cx, json!({"command": "ls", "timeout_ms": "soon"})).await;
    assert!(r.is_error());
    assert!(cx.asks().is_empty(), "nothing ran");
}
