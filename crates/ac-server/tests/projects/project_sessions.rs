//! Sessions on a trusted project's own agents: creating and running one,
//! MCP servers scoped to the project, paths refused outside the root, file
//! bounds, changes picked up, trust withdrawn during and after a turn, and
//! drivers made for one project.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::common::*;
use crate::project::*;
use ac_driver_api::Driver;
use ac_protocol::driver::{McpHttpServer, McpServer, McpStdioServer};
use ac_protocol::methods::{TurnStart, TurnStartParams};
use ac_protocol::model::{OptionResolution, Resolution};
use ac_protocol::{DriverKind, ErrorCode};
use ac_server::Limits;
use ac_server::config::AgentDefinition;
use ac_server::services::{ProjectDriverContext, ProjectDrivers};
use ac_server::testing::{TestClient, TestServer};

fn stdio(name: &str, program: &str) -> McpServer {
    McpServer::Stdio(McpStdioServer {
        name: name.into(),
        command: vec![program.into()],
        env: BTreeMap::new(),
        cwd: None,
    })
}

fn names(servers: &[McpServer]) -> Vec<String> {
    servers
        .iter()
        .map(|s| match s {
            McpServer::Stdio(x) => format!("{}={}", x.name, x.command[0]),
            McpServer::Http(McpHttpServer { name, url, .. }) => format!("{name}={url}"),
            other => format!("{other:?}"),
        })
        .collect()
}

async fn try_start(
    c: &mut TestClient,
    sid: &ac_protocol::SessionId,
    prompt: &str,
) -> Result<(), ac_server::testing::TestError> {
    c.call::<TurnStart>(TurnStartParams {
        session_id: sid.clone(),
        input: text(prompt),
        idempotency_key: None,
    })
    .await
    .map(|_| ())
}

#[tokio::test(start_paused = true)]
async fn a_session_on_a_project_agent_runs_a_turn() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();
    let s = create_in(&mut c, &p.id, "helper").await.unwrap();
    assert_eq!(s.agent_id.as_str(), "helper");
    subscribe(&mut c, &s.id, None).await;
    let events = run_turn(&mut c, &s.id, "hello").await;
    assert_eq!(agent_texts(&events), vec!["You said: hello"]);
}

#[tokio::test(start_paused = true)]
async fn mcp_servers_and_prompts_a_project_defines_reach_that_projects_sessions_only() {
    let a = Root::new();
    a.config(
        "[mcp.github]\ncommand = [\"project-gh\"]\n\n[mcp.docs]\ntype = \"http\"\nurl = \"https://docs.example\"\n\n[agents.pa]\ndriver = \"rec\"\nmcp = [\"docs\", \"github\"]\n",
    );
    a.agent(
        "pb",
        "---\ndriver: rec\n---\nYou are the project's agent.\n",
    );
    let b = Root::new();
    let rec = Recorder::new("rec");
    let mut user = BTreeMap::new();
    user.insert("github".to_owned(), stdio("github", "user-gh"));
    let mut u = AgentDefinition::new("u", "rec", "User agent");
    u.mcp_servers = vec![stdio("github", "user-gh")];
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(u)
        .user_mcp(user)
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let pa = add(&mut c, &a.root()).await;
    let pb = add(&mut c, &b.root()).await;
    trust(&mut c, &pa.id, true).await.unwrap();

    create_in(&mut c, &pa.id, "pa").await.unwrap();
    create_in(&mut c, &pa.id, "pb").await.unwrap();
    create_in(&mut c, &pa.id, "u").await.unwrap();
    create_in(&mut c, &pb.id, "u").await.unwrap();
    let opens = rec.opened();
    assert_eq!(
        names(&opens[0].mcp_servers),
        vec!["docs=https://docs.example", "github=project-gh"]
    );
    assert_eq!(
        opens[1].system_prompt.as_deref(),
        Some("You are the project's agent.")
    );
    // The user's agent in the project gets the project's `github`; in
    // another project, the user's own.
    assert_eq!(names(&opens[2].mcp_servers), vec!["github=project-gh"]);
    assert_eq!(names(&opens[3].mcp_servers), vec!["github=user-gh"]);
    // The project's agents are unknown elsewhere.
    let err = create_in(&mut c, &pb.id, "pa").await.unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::NOT_FOUND);
}

#[tokio::test(start_paused = true)]
async fn files_that_lead_outside_the_root_are_refused() {
    let outside = Root::new();
    outside.agent("escaped", &mock_agent_file("Escaped"));
    let secret = outside.write("secret.md", &mock_agent_file("Secret"));

    let a = Root::new();
    symlink(
        &outside.path().join(".agentcode"),
        &a.path().join(".agentcode"),
    );
    let b = Root::new();
    b.agent("fine", &mock_agent_file("Fine"));
    symlink(&secret, &b.path().join(".agentcode/agents/linked.md"));
    // A link that stays inside the root is fine.
    let inner = b.write("docs/inner.md", &mock_agent_file("Inner"));
    symlink(&inner, &b.path().join(".agentcode/agents/inner.md"));

    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let pa = add(&mut c, &a.root()).await;
    let pb = add(&mut c, &b.root()).await;
    assert!(!pa.local_config);
    trust(&mut c, &pa.id, true).await.unwrap();
    trust(&mut c, &pb.id, true).await.unwrap();

    let r = preview(&mut c, &pa.id).await;
    assert!(r.files.is_empty() && r.agents.is_empty());
    assert_eq!(r.problems[0].file.as_deref(), Some(".agentcode"));
    assert!(
        r.problems[0].message.contains("outside"),
        "{:?}",
        r.problems
    );
    assert_eq!(ids(&agents(&mut c, Some(&pa.id)).await), vec!["mock"]);

    let r = preview(&mut c, &pb.id).await;
    let linked = r
        .files
        .iter()
        .find(|f| f.path == ".agentcode/agents/linked.md")
        .unwrap();
    assert!(linked.problem.as_deref().unwrap().contains("outside"));
    assert_eq!(
        ids(&agents(&mut c, Some(&pb.id)).await),
        vec!["mock", "fine", "inner"]
    );
}

#[tokio::test(start_paused = true)]
async fn the_number_and_size_of_files_are_bounded() {
    let root = Root::new();
    root.agent("a", &mock_agent_file("A"));
    root.agent("b", &format!("{}{}", mock_agent_file("B"), "x".repeat(400)));
    root.agent("c", &mock_agent_file("C"));
    root.config(&format!("# {}\n", "y".repeat(400)));
    let limits = Limits {
        project_agent_files: 2,
        project_file_bytes: 300,
        ..Limits::default()
    };
    let ts = TestServer::builder().limits(limits).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let r = preview(&mut c, &p.id).await;
    let files: Vec<_> = r.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        files,
        vec![
            ".agentcode/config.toml",
            ".agentcode/agents/a.md",
            ".agentcode/agents/b.md"
        ]
    );
    assert!(r.files[0].problem.as_deref().unwrap().contains("larger"));
    assert!(r.files[2].problem.as_deref().unwrap().contains("larger"));
    assert!(
        r.problems
            .iter()
            .any(|p| p.message.contains("only the first 2")),
        "{:?}",
        r.problems
    );
    trust(&mut c, &p.id, true).await.unwrap();
    assert_eq!(ids(&agents(&mut c, Some(&p.id)).await), vec!["mock", "a"]);
}

#[tokio::test(start_paused = true)]
async fn a_changed_file_is_picked_up_and_an_open_session_keeps_its_definition() {
    let root = Root::new();
    root.agent("pa", "---\ndriver: rec\nname: One\n---\nPrompt one.\n");
    let rec = Recorder::new("rec");
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .mock_agent("mock", serde_json::json!({}))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();
    let s = create_in(&mut c, &p.id, "pa").await.unwrap();
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "first").await;

    root.agent("pa", "---\ndriver: rec\nname: Two\n---\nPrompt two.\n");
    let listed = agents(&mut c, Some(&p.id)).await;
    assert_eq!(listed[1].name, "Two");
    run_turn(&mut c, &s.id, "second").await;
    let opens = rec.opened();
    assert_eq!(opens.len(), 1, "the open session was not reopened");
    assert_eq!(opens[0].system_prompt.as_deref(), Some("Prompt one."));

    create_in(&mut c, &p.id, "pa").await.unwrap();
    assert_eq!(
        rec.opened()[1].system_prompt.as_deref(),
        Some("Prompt two.")
    );
}

#[tokio::test(start_paused = true)]
async fn withdrawing_trust_lets_a_running_turn_finish_then_refuses_more() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("agentcode.db");
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let store = ac_store::Store::open(&db).await.unwrap();
    let ts = TestServer::builder().store(store).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();
    let s = create_in(&mut c, &p.id, "helper").await.unwrap();
    let other = create_in(&mut c, &p.id, "mock").await.unwrap();
    subscribe(&mut c, &s.id, None).await;
    subscribe(&mut c, &other.id, None).await;

    start(&mut c, &s.id, "script: permission").await;
    let events = c.until("request.opened").await.unwrap();
    let req = opened_request(&events).unwrap();
    trust(&mut c, &p.id, false).await.unwrap();
    assert!(ids(&agents(&mut c, Some(&p.id)).await) == vec!["mock"]);
    respond(
        &mut c,
        &s.id,
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "allow".into(),
            note: None,
        }),
    )
    .await
    .unwrap();
    let done = c.until("turn.completed").await.unwrap();
    assert_eq!(
        turn_completed(&done).status,
        ac_protocol::model::TurnStatus::Completed
    );

    let err = try_start(&mut c, &s.id, "again").await.unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::INVALID_STATE);
    let m = message(&err);
    assert!(
        m.contains("no longer trusted") && m.contains("projects trust"),
        "{m}"
    );
    // A session on the server's own agent in the same project goes on.
    let events = run_turn(&mut c, &other.id, "still here").await;
    assert_eq!(agent_texts(&events), vec!["You said: still here"]);

    // After a restart it cannot reopen either; trusted again, it can.
    drop(c);
    ts.server.shutdown().await;
    let store = ac_store::Store::open(&db).await.unwrap();
    let ts2 = TestServer::builder().store(store).start().await.unwrap();
    let mut d = ts2.client().await.unwrap();
    let err = try_start(&mut d, &s.id, "after restart").await.unwrap_err();
    assert!(
        message(&err).contains("no longer trusted"),
        "{}",
        message(&err)
    );
    trust(&mut d, &p.id, true).await.unwrap();
    subscribe(&mut d, &s.id, None).await;
    let events = run_turn(&mut d, &s.id, "trusted again").await;
    assert_eq!(agent_texts(&events), vec!["You said: trusted again"]);
}

/// Hands out `made` for kind `rec` in a project with agent files.
struct Made {
    made: Arc<dyn Driver>,
}

impl ProjectDrivers for Made {
    fn driver(&self, kind: &DriverKind, p: ProjectDriverContext<'_>) -> Option<Arc<dyn Driver>> {
        (kind.as_str() == "rec" && !p.agent_files.is_empty()).then(|| self.made.clone())
    }
}

#[tokio::test(start_paused = true)]
async fn a_driver_made_for_a_trusted_project_runs_its_sessions() {
    let root = Root::new();
    root.agent("pa", "---\ndriver: rec\n---\n");
    let other = Root::new();
    let base = Recorder::new("rec");
    let made = Recorder::new("rec");
    let ts = TestServer::builder()
        .driver("rec", base.clone())
        .agent(AgentDefinition::new("u", "rec", "User agent"))
        .project_drivers(Arc::new(Made { made: made.clone() }))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let q = add(&mut c, &other.root()).await;
    // Untrusted: the registered driver.
    create_in(&mut c, &p.id, "u").await.unwrap();
    trust(&mut c, &p.id, true).await.unwrap();
    create_in(&mut c, &p.id, "pa").await.unwrap();
    create_in(&mut c, &p.id, "u").await.unwrap();
    create_in(&mut c, &q.id, "u").await.unwrap();
    assert_eq!(base.opened().len(), 2);
    let made_opens: Vec<_> = made
        .opened()
        .iter()
        .map(|o| o.agent_id.to_string())
        .collect();
    assert_eq!(made_opens, vec!["pa", "u"]);
}

#[tokio::test(start_paused = true)]
async fn moving_reopens_the_global_agent_under_destination_trust_only() {
    let source = Root::new();
    source.agent("local", &mock_agent_file("Local"));
    source.config("[mcp.docs]\ncommand = [\"source-docs\"]\n");
    let target = Root::new();
    let rec = Recorder::new("rec");
    let mut agent = AgentDefinition::new("user", "rec", "User");
    agent.mcp_servers = vec![stdio("docs", "user-docs")];
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(agent)
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let a = add(&mut c, &source.root()).await;
    let b = add(&mut c, &target.root()).await;
    trust(&mut c, &a.id, true).await.unwrap();
    let params = |id: &ac_protocol::SessionId| {
        serde_json::json!({
            "session_id": id, "from_project_id": a.id, "project_id": b.id
        })
    };
    let local = create_in(&mut c, &a.id, "local").await.unwrap();
    let err = c
        .request("session/move", params(&local.id))
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::INVALID_STATE);

    let global = create_in(&mut c, &a.id, "user").await.unwrap();
    c.request("session/move", params(&global.id)).await.unwrap();
    let opens = rec.opened();
    assert_eq!(opens.len(), 2);
    assert!(opens[0].project_trusted);
    assert_eq!(names(&opens[0].mcp_servers), vec!["docs=source-docs"]);
    assert_eq!(opens[1].cwd, b.root);
    assert!(opens[1].resume.is_some());
    assert!(!opens[1].project_trusted);
    assert_eq!(names(&opens[1].mcp_servers), vec!["docs=user-docs"]);
}
