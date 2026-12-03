//! Withdrawing trust from a project stops its files taking effect in
//! sessions on the server's own agents too: a session that ran with the
//! project's MCP servers reopens without them before its next turn or fork,
//! even when its driver cannot resume.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "common/project.rs"]
mod project;

use std::collections::BTreeMap;
use std::sync::Arc;

use ac_protocol::driver::{McpServer, McpStdioServer};
use ac_protocol::methods::{SessionFork, SessionForkParams};
use ac_server::config::AgentDefinition;
use ac_server::testing::{TestClient, TestServer};
use common::*;
use project::*;
use serde_json::json;

fn stdio(name: &str, program: &str) -> McpServer {
    McpServer::Stdio(McpStdioServer {
        name: name.into(),
        command: vec![program.into()],
        env: BTreeMap::new(),
        cwd: None,
    })
}

fn programs(servers: &[McpServer]) -> Vec<String> {
    servers
        .iter()
        .map(|s| match s {
            McpServer::Stdio(x) => x.command[0].clone(),
            other => format!("{other:?}"),
        })
        .collect()
}

/// A server with a user agent `u` on a recording mock that cannot resume,
/// using the user's MCP server `github`, and a trusted project that
/// replaces `github`.
async fn setup(
    root: &Root,
) -> (
    TestServer,
    TestClient,
    Arc<Recorder>,
    ac_protocol::ProjectId,
) {
    root.config("[mcp.github]\ncommand = [\"project-gh\"]\n");
    let rec = Recorder::new("rec");
    let mut user = BTreeMap::new();
    user.insert("github".to_owned(), stdio("github", "user-gh"));
    let mut u = AgentDefinition::new("u", "rec", "User agent");
    u.mcp_servers = vec![stdio("github", "user-gh")];
    u.settings.insert(
        "capabilities".into(),
        json!({"resume": false, "fork": true}),
    );
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(u)
        .user_mcp(user)
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();
    (ts, c, rec, p.id)
}

#[tokio::test(start_paused = true)]
async fn a_session_that_cannot_resume_drops_the_projects_mcp_servers_once_untrusted() {
    let root = Root::new();
    let (_ts, mut c, rec, pid) = setup(&root).await;
    let s = create_in(&mut c, &pid, "u").await.unwrap();
    assert_eq!(programs(&rec.opened()[0].mcp_servers), vec!["project-gh"]);
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "while trusted").await;
    assert_eq!(rec.opened().len(), 1);

    trust(&mut c, &pid, false).await.unwrap();
    let events = run_turn(&mut c, &s.id, "after").await;
    assert_eq!(agent_texts(&events), vec!["You said: after"]);
    let opens = rec.opened();
    assert_eq!(opens.len(), 2, "the driver session is opened again");
    assert_eq!(programs(&opens[1].mcp_servers), vec!["user-gh"]);
}

#[tokio::test(start_paused = true)]
async fn a_fork_after_trust_is_withdrawn_opens_without_the_projects_files() {
    let root = Root::new();
    let (_ts, mut c, rec, pid) = setup(&root).await;
    let s = create_in(&mut c, &pid, "u").await.unwrap();
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "while trusted").await;

    trust(&mut c, &pid, false).await.unwrap();
    c.call::<SessionFork>(SessionForkParams {
        session_id: s.id.clone(),
        turn_id: None,
        title: None,
        workspace: None,
        idempotency_key: None,
    })
    .await
    .unwrap();
    let opens = rec.opened();
    assert!(opens.len() >= 2);
    for o in &opens[1..] {
        assert_eq!(programs(&o.mcp_servers), vec!["user-gh"]);
    }
}
