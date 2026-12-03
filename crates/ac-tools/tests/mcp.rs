//! The MCP client against a fake server, over stdio and streamable HTTP.
//!
//! This test target has its own `main` (`harness = false`): when started with
//! `AC_TOOLS_FAKE_MCP` set, the binary is the fake stdio server; otherwise it
//! runs the tests below. Arguments that do not start with `-` filter tests by
//! name.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;
#[path = "mcp/fake.rs"]
mod fake;

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ac_protocol::driver::{McpHttpServer, McpServer, McpSseServer, McpStdioServer};
use ac_protocol::model::ToolKind;
use ac_tools::mcp::{McpClient, McpConnection, McpSettings};
use ac_tools::{Action, McpError, ModelPart, ToolOutcome, ToolRegistry};
use common::{Policy, TestCx};
use serde_json::json;

type TestFn = fn() -> Pin<Box<dyn Future<Output = ()> + Send>>;

fn main() {
    if std::env::var_os(fake::ENV).is_some() {
        fake::run_stdio();
        return;
    }
    let filters: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .collect();
    let tests: &[(&str, TestFn)] = &[
        ("stdio_lists_and_calls_tools", || {
            Box::pin(stdio_lists_and_calls_tools())
        }),
        ("stdio_server_crash_is_survived", || {
            Box::pin(stdio_server_crash_is_survived())
        }),
        ("stdio_server_hang_is_survived", || {
            Box::pin(stdio_server_hang_is_survived())
        }),
        ("cancel_stops_a_hung_call", || {
            Box::pin(cancel_stops_a_hung_call())
        }),
        ("permission_and_validation_come_first", || {
            Box::pin(permission_and_validation_come_first())
        }),
        ("bad_servers_fail_to_connect", || {
            Box::pin(bad_servers_fail_to_connect())
        }),
        ("http_lists_and_calls_tools", || {
            Box::pin(http_lists_and_calls_tools())
        }),
        ("http_server_restart_is_survived", || {
            Box::pin(http_server_restart_is_survived())
        }),
    ];
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut failed = Vec::new();
    let mut ran = 0;
    for (name, test) in tests {
        if !filters.is_empty() && !filters.iter().any(|f| name.contains(f.as_str())) {
            continue;
        }
        ran += 1;
        let outcome = rt.block_on(async { tokio::spawn(test()).await });
        match outcome {
            Ok(()) => println!("test {name} ... ok"),
            Err(_) => {
                println!("test {name} ... FAILED");
                failed.push(*name);
            }
        }
    }
    println!(
        "\ntest result: {}. {} passed; {} failed",
        if failed.is_empty() { "ok" } else { "FAILED" },
        ran - failed.len(),
        failed.len()
    );
    if !failed.is_empty() {
        std::process::exit(1);
    }
}

fn stdio_config(name: &str) -> McpServer {
    let exe = std::env::current_exe().unwrap();
    McpServer::Stdio(McpStdioServer {
        name: name.to_owned(),
        command: vec![exe.to_string_lossy().into_owned()],
        env: BTreeMap::from([(fake::ENV.to_owned(), "1".to_owned())]),
        cwd: None,
    })
}

fn quick() -> McpSettings {
    McpSettings {
        connect_timeout: Duration::from_secs(10),
        list_timeout: Duration::from_secs(10),
        call_timeout: Duration::from_secs(1),
    }
}

async fn registry_for(servers: &[McpServer], settings: McpSettings) -> (ToolRegistry, McpClient) {
    let cwd = std::env::temp_dir();
    let startup = McpClient::connect_all(servers, &cwd, settings).await;
    assert!(startup.errors.is_empty(), "{:?}", startup.errors);
    let (tools, errors) = startup.client.tools().await;
    assert!(errors.is_empty(), "{errors:?}");
    let mut reg = ToolRegistry::with_builtins();
    assert!(reg.register_sorted(tools).is_empty());
    (reg, startup.client)
}

async fn call_pid(reg: &ToolRegistry, cx: &TestCx, tool: &str) -> u32 {
    let r = reg.run(tool, json!({}), cx).await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    r.model_text().trim().parse().unwrap()
}

fn is_alive(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(_) => false,
        Ok(stat) => {
            let state = stat.rsplit(')').next().unwrap_or("").trim_start();
            !state.starts_with('Z') && !state.starts_with('X')
        }
    }
}

async fn stdio_lists_and_calls_tools() {
    let (reg, client) = registry_for(&[stdio_config("fake")], quick()).await;
    let names = reg.names();
    for t in ["fake/echo", "fake/fail", "fake/hang", "fake/image"] {
        assert!(names.contains(&t), "{names:?}");
    }
    // Built-ins first, MCP tools after, sorted.
    assert_eq!(names[0], "read");
    let mcp: Vec<&str> = names.iter().copied().filter(|n| n.contains('/')).collect();
    let mut sorted = mcp.clone();
    sorted.sort_unstable();
    assert_eq!(mcp, sorted);

    let spec = reg.spec("fake/echo").unwrap();
    assert_eq!(spec.kind, ToolKind::Mcp);
    assert!(spec.read_only);
    assert_eq!(spec.description, "Echo the text back");
    assert_eq!(spec.input_schema["required"], json!(["text"]));

    let cx = TestCx::new();
    let r = reg.run("fake/echo", json!({"text": "hi"}), &cx).await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    assert_eq!(r.model_text(), "echo: hi");
    let ask = &cx.asks()[0];
    assert_eq!(ask.action, Action::Mcp);
    assert_eq!(ask.resource, "fake:echo");

    let r = reg.run("fake/fail", json!({}), &cx).await;
    assert_eq!(r.outcome, ToolOutcome::Error);
    assert_eq!(r.model_text(), "it failed");

    let r = reg.run("fake/image", json!({}), &cx).await;
    assert_eq!(r.outcome, ToolOutcome::Success);
    assert!(r.model.iter().any(|p| matches!(
        p,
        ModelPart::Image { media_type, data } if media_type == "image/png" && data == "iVBORw=="
    )));
    client.shutdown().await;
}

async fn stdio_server_crash_is_survived() {
    let (reg, client) = registry_for(&[stdio_config("fake")], quick()).await;
    let cx = TestCx::new();
    let first = call_pid(&reg, &cx, "fake/pid").await;
    let r = reg.run("fake/crash", json!({}), &cx).await;
    assert_eq!(r.outcome, ToolOutcome::Error, "{}", r.model_text());
    assert!(r.model_text().contains("fake"), "{}", r.model_text());
    // The next call starts the server again.
    let second = call_pid(&reg, &cx, "fake/pid").await;
    assert_ne!(first, second);
    let r = reg.run("fake/echo", json!({"text": "back"}), &cx).await;
    assert_eq!(r.model_text(), "echo: back");
    client.shutdown().await;
}

async fn stdio_server_hang_is_survived() {
    let (reg, client) = registry_for(&[stdio_config("fake")], quick()).await;
    let cx = TestCx::new();
    let first = call_pid(&reg, &cx, "fake/pid").await;
    let start = Instant::now();
    let r = reg.run("fake/hang", json!({}), &cx).await;
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(r.outcome, ToolOutcome::Error);
    assert!(r.model_text().contains("no answer"), "{}", r.model_text());
    // The hung server was stopped and a new one answers.
    let second = call_pid(&reg, &cx, "fake/pid").await;
    assert_ne!(first, second);
    // Checked through /proc, so only on Linux.
    let mut gone = !cfg!(target_os = "linux");
    for _ in 0..50 {
        if gone {
            break;
        }
        if !is_alive(first) {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(gone, "the hung server {first} is still running");
    client.shutdown().await;
}

async fn cancel_stops_a_hung_call() {
    let settings = McpSettings {
        call_timeout: Duration::from_secs(60),
        ..quick()
    };
    let (reg, client) = registry_for(&[stdio_config("fake")], settings).await;
    let reg = Arc::new(reg);
    let cx = Arc::new(TestCx::new());
    let (reg2, cx2) = (reg.clone(), cx.clone());
    let start = Instant::now();
    let task = tokio::spawn(async move { reg2.run("fake/hang", json!({}), cx2.as_ref()).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    cx.cancel.cancel();
    let r = task.await.unwrap();
    assert_eq!(r.outcome, ToolOutcome::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(5));
    // The server is still usable.
    let cx = TestCx::new();
    let r = reg
        .run("fake/echo", json!({"text": "still here"}), &cx)
        .await;
    assert_eq!(r.model_text(), "echo: still here");
    client.shutdown().await;
}

async fn permission_and_validation_come_first() {
    let (reg, client) = registry_for(&[stdio_config("fake")], quick()).await;
    let cx = TestCx::with_policy(Policy::Deny(Action::Mcp));
    let r = reg.run("fake/crash", json!({}), &cx).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("Permission denied"));
    // The server did not crash: it was never called.
    assert!(client.servers()[0].is_connected().await);
    let cx = TestCx::new();
    let r = reg.run("fake/echo", json!({"text": 5}), &cx).await;
    assert!(r.is_error());
    assert!(r.model_text().contains("Invalid input"));
    assert!(cx.asks().is_empty());
    client.shutdown().await;
}

async fn bad_servers_fail_to_connect() {
    let cwd = std::env::temp_dir();
    let settings = McpSettings {
        connect_timeout: Duration::from_millis(800),
        ..quick()
    };
    let stdio = |name: &str, command: &[&str]| {
        McpServer::Stdio(McpStdioServer {
            name: name.to_owned(),
            command: command.iter().map(|s| (*s).to_owned()).collect(),
            env: BTreeMap::new(),
            cwd: None,
        })
    };
    let servers = [
        stdio("missing", &["/nonexistent/agentcode-mcp-server"]),
        stdio("exits", &["sh", "-c", "exit 1"]),
        stdio("silent", &["sleep", "30"]),
        stdio("empty", &[]),
        McpServer::Sse(McpSseServer {
            name: "old".to_owned(),
            url: "http://127.0.0.1:9/sse".to_owned(),
            headers: BTreeMap::new(),
        }),
        stdio_config("good"),
    ];
    let start = Instant::now();
    let startup = McpClient::connect_all(&servers, &cwd, settings).await;
    assert!(start.elapsed() < Duration::from_secs(8));
    assert_eq!(startup.client.servers().len(), 1);
    assert_eq!(startup.client.servers()[0].name(), "good");
    let errs = &startup.errors;
    assert_eq!(errs.len(), 5, "{errs:?}");
    assert!(matches!(&errs[0], McpError::Spawn { server, .. } if server == "missing"));
    assert!(matches!(&errs[1], McpError::Protocol { server, .. } if server == "exits"));
    assert!(matches!(&errs[2], McpError::Timeout { server, .. } if server == "silent"));
    assert!(matches!(&errs[3], McpError::Config { server, .. } if server == "empty"));
    assert!(
        matches!(&errs[4], McpError::UnsupportedTransport { transport, .. } if transport == "sse")
    );
    startup.client.shutdown().await;
}

fn http_config(url: String) -> McpServer {
    McpServer::Http(McpHttpServer {
        name: "web".to_owned(),
        url,
        headers: BTreeMap::from([("X-Test".to_owned(), "1".to_owned())]),
    })
}

async fn http_lists_and_calls_tools() {
    let server = fake::HttpFake::start("127.0.0.1:0".parse().unwrap()).await;
    let (reg, client) = registry_for(&[http_config(server.url())], quick()).await;
    assert!(reg.names().contains(&"web/echo"));
    let cx = TestCx::new();
    let r = reg.run("web/echo", json!({"text": "over http"}), &cx).await;
    assert_eq!(r.outcome, ToolOutcome::Success, "{}", r.model_text());
    assert_eq!(r.model_text(), "echo: over http");
    let r = reg.run("web/fail", json!({}), &cx).await;
    assert_eq!(r.outcome, ToolOutcome::Error);
    let r = reg.run("web/hang", json!({}), &cx).await;
    assert_eq!(r.outcome, ToolOutcome::Error);
    assert!(r.model_text().contains("no answer"), "{}", r.model_text());
    let r = reg
        .run("web/echo", json!({"text": "after hang"}), &cx)
        .await;
    assert_eq!(r.model_text(), "echo: after hang");
    client.shutdown().await;
    server.stop();
}

async fn http_server_restart_is_survived() {
    let server = fake::HttpFake::start("127.0.0.1:0".parse().unwrap()).await;
    let addr = server.addr;
    let conn = McpConnection::connect(http_config(server.url()), &std::env::temp_dir(), quick())
        .await
        .unwrap();
    assert_eq!(conn.list_tools().await.unwrap().len(), 6);
    server.stop();
    tokio::time::sleep(Duration::from_millis(200)).await;
    // The server is gone: the call fails with an error, not a hang or panic.
    let err = conn.call_tool("echo", None).await.unwrap_err();
    assert!(err.to_string().contains("web"), "{err}");
    // It comes back on the same address; the next call reconnects.
    let again = fake::HttpFake::start(addr).await;
    let mut ok = false;
    for _ in 0..20 {
        let mut args = serde_json::Map::new();
        args.insert("text".to_owned(), json!("again"));
        if let Ok(r) = conn.call_tool("echo", Some(args)).await {
            ok = r.is_error != Some(true);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(ok, "did not reconnect");
    conn.shutdown().await;
    again.stop();
}
