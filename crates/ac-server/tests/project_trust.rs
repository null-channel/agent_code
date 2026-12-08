//! Trusting a project: untrusted by default, the preview, `project/trust`
//! with its event, scopes and idempotency, `local_config`, and which agents
//! a project's files add to listings.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "common/project.rs"]
mod project;

use ac_protocol::events::{EventPayload, ProjectChangeReason};
use ac_protocol::methods::{
    AgentProbe, AgentProbeParams, AuthTokenCreate, AuthTokenCreateParams, McpTransport,
    ProjectConfig, ProjectConfigFileKind, ProjectConfigParams, ProjectList, ProjectListParams,
    ProjectRemove, ProjectRemoveParams, ProjectTrust, ProjectTrustParams, ServerSubscribe,
    ServerSubscribeParams,
};
use ac_protocol::model::{AgentOrigin, PermissionMode, Scope};
use ac_protocol::{AgentId, ErrorCode};
use ac_server::PeerInfo;
use ac_server::config::AgentDefinition;
use ac_server::testing::{TestClient, TestServer};
use project::*;
use serde_json::json;

fn code(e: &ac_server::testing::TestError) -> ErrorCode {
    e.rpc().expect("an rpc error").code
}

async fn token_client(ts: &TestServer, admin: &mut TestClient, scopes: Vec<Scope>) -> TestClient {
    let secret = admin
        .call::<AuthTokenCreate>(AuthTokenCreateParams {
            name: "t".into(),
            scopes,
            expires_at: None,
            idempotency_key: None,
        })
        .await
        .unwrap()
        .secret;
    let mut c = ts.raw_client(PeerInfo::network(None));
    c.initialize(Some(&secret)).await.unwrap();
    c
}

#[tokio::test(start_paused = true)]
async fn a_project_starts_untrusted_and_its_files_are_not_loaded() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    assert!(!p.trusted);
    assert!(p.local_config);

    // Not listed, with or without the project.
    assert_eq!(ids(&agents(&mut c, Some(&p.id)).await), vec!["mock"]);
    assert_eq!(ids(&agents(&mut c, None).await), vec!["mock"]);
    let err = c
        .call::<AgentProbe>(AgentProbeParams {
            machine_id: None,
            agent_id: AgentId::from("helper"),
            project_id: Some(p.id.clone()),
        })
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::NOT_FOUND);

    // A session on it says the project is not trusted and how to trust it.
    let err = create_in(&mut c, &p.id, "helper").await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::INVALID_STATE);
    let m = message(&err);
    assert!(m.contains("not trusted"), "{m}");
    assert!(m.contains("agentcode projects trust"), "{m}");
    // An agent nobody defines is still not found.
    let err = create_in(&mut c, &p.id, "ghost").await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::NOT_FOUND);

    // An unknown project is not found.
    let err = c
        .call::<ProjectConfig>(ProjectConfigParams {
            project_id: ac_protocol::ProjectId::generate(),
        })
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::NOT_FOUND);
}

#[tokio::test(start_paused = true)]
async fn the_preview_lists_files_agents_servers_and_problems_without_values() {
    let root = Root::new();
    root.config(
        r#"
[server]
data_dir = "/elsewhere"

[telemetry]
enabled = true

[mcp.docs]
type = "http"
url = "https://docs.example/mcp"
headers = { Authorization = "Bearer HEADER-SECRET" }

[mcp.tools]
command = ["tool-server", "--stdio"]
cwd = "tools"
env = { TOOL_TOKEN = "ENV-SECRET" }

[mcp.mock-user]
command = ["replacement"]

[agents.runner]
driver = "acp"
name = "Runner"
command = ["my-agent", "--acp"]
env = { RUNNER_KEY = "AGENT-SECRET" }
mcp = ["docs"]
"#,
    );
    root.agent(
        "mock",
        "---\nmodel: m-1\npermission_mode: plan\npermissions: []\n---\nBe careful.\n",
    );
    root.agent("broken", "---\ndriver: [unclosed\n---\n");
    root.agent("nowhere", "---\ndriver: nosuchdriver\n---\n");
    let mut user = std::collections::BTreeMap::new();
    user.insert(
        "mock-user".to_owned(),
        ac_protocol::driver::McpServer::Stdio(ac_protocol::driver::McpStdioServer {
            name: "mock-user".into(),
            command: vec!["user-server".into()],
            env: Default::default(),
            cwd: None,
        }),
    );
    let ts = TestServer::builder().user_mcp(user).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let r = preview(&mut c, &p.id).await;
    assert!(!r.trusted);

    let text = serde_json::to_string(&r).unwrap();
    for secret in ["HEADER-SECRET", "ENV-SECRET", "AGENT-SECRET", "/elsewhere"] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }

    let files: Vec<_> = r.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        files,
        vec![
            ".agentcode/config.toml",
            ".agentcode/agents/broken.md",
            ".agentcode/agents/mock.md",
            ".agentcode/agents/nowhere.md",
        ]
    );
    assert_eq!(r.files[0].kind, ProjectConfigFileKind::Config);
    assert!(r.files[1].problem.is_some());
    assert!(r.files[2].problem.is_none());

    let runner = r.agents.iter().find(|a| a.id.as_str() == "runner").unwrap();
    assert_eq!(runner.file, ".agentcode/config.toml");
    assert_eq!(runner.driver.as_ref().unwrap().as_str(), "acp");
    assert_eq!(runner.name.as_deref(), Some("Runner"));
    assert_eq!(
        runner.command.as_deref(),
        Some(&["my-agent".to_owned(), "--acp".to_owned()][..])
    );
    assert_eq!(runner.env, vec!["RUNNER_KEY"]);
    assert_eq!(runner.mcp, vec!["docs"]);
    assert_eq!(runner.replaces, None);

    // The agent file without a driver replaces the server's `mock`.
    let mock = r.agents.iter().find(|a| a.id.as_str() == "mock").unwrap();
    assert_eq!(mock.driver, None);
    assert_eq!(mock.replaces, Some(AgentOrigin::BuiltIn));
    assert_eq!(mock.model.as_deref(), Some("m-1"));
    assert_eq!(mock.permission_mode, Some(PermissionMode::Plan));
    assert!(mock.permission_rules);

    let docs = r.mcp_servers.iter().find(|s| s.name == "docs").unwrap();
    assert_eq!(docs.transport, McpTransport::Http);
    assert_eq!(docs.url.as_deref(), Some("https://docs.example/mcp"));
    assert_eq!(docs.headers, vec!["Authorization"]);
    assert!(!docs.replaces);
    let tools = r.mcp_servers.iter().find(|s| s.name == "tools").unwrap();
    assert_eq!(tools.transport, McpTransport::Stdio);
    assert_eq!(tools.command.as_ref().unwrap()[0], "tool-server");
    assert_eq!(tools.cwd.as_deref(), Some("tools"));
    assert_eq!(tools.env, vec!["TOOL_TOKEN"]);
    let replaced = r
        .mcp_servers
        .iter()
        .find(|s| s.name == "mock-user")
        .unwrap();
    assert!(replaced.replaces);

    // Tables a project may not set, and drivers the server lacks.
    let keys: Vec<_> = r.problems.iter().filter_map(|p| p.key.as_deref()).collect();
    assert!(keys.contains(&"server"), "{keys:?}");
    assert!(keys.contains(&"telemetry"), "{keys:?}");
    assert!(keys.contains(&"agents.runner.driver"), "{keys:?}");
    assert!(
        r.problems
            .iter()
            .any(|p| p.file.as_deref() == Some(".agentcode/agents/nowhere.md")),
        "{:?}",
        r.problems
    );
}

#[tokio::test(start_paused = true)]
async fn trust_and_untrust_publish_on_the_feed_and_only_trust_sets_the_flag() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    c.call::<ServerSubscribe>(ServerSubscribeParams {})
        .await
        .unwrap();
    // `project/add` ignores a `trusted` it is sent.
    let added = c
        .request("project/add", json!({"root": root.root(), "trusted": true}))
        .await
        .unwrap();
    assert!(added["project"].get("trusted").is_none(), "{added}");
    let pid: ac_protocol::ProjectId =
        serde_json::from_value(added["project"]["id"].clone()).unwrap();
    let events = c.until("project.changed").await.unwrap();
    assert!(matches!(
        &events.last().unwrap().payload,
        EventPayload::ProjectChanged(d) if d.reason == Some(ProjectChangeReason::Added)
    ));

    let p = trust(&mut c, &pid, true).await.unwrap();
    assert!(p.trusted && p.local_config);
    let events = c.until("project.changed").await.unwrap();
    match &events.last().unwrap().payload {
        EventPayload::ProjectChanged(d) => {
            assert!(d.project.trusted && !d.removed);
            assert!(d.project.local_config);
            assert_eq!(d.reason, Some(ProjectChangeReason::Trusted));
        }
        other => panic!("{other:?}"),
    }
    // Setting the same value succeeds and announces nothing.
    assert!(trust(&mut c, &pid, true).await.unwrap().trusted);
    let listed = c
        .call::<ProjectList>(ProjectListParams {})
        .await
        .unwrap()
        .projects;
    let mine = listed.iter().find(|x| x.id == pid).unwrap();
    assert!(mine.trusted && mine.local_config);
    assert!(
        c.take_events()
            .iter()
            .all(|e| e.event_type() != "project.changed")
    );
    // Adding the same root again returns it as it is.
    assert!(add(&mut c, &root.root()).await.trusted);

    let p = trust(&mut c, &pid, false).await.unwrap();
    assert!(!p.trusted);
    let events = c.until("project.changed").await.unwrap();
    assert!(matches!(
        &events.last().unwrap().payload,
        EventPayload::ProjectChanged(d)
            if !d.project.trusted && d.reason == Some(ProjectChangeReason::Untrusted)
    ));

    // Removed and added again: untrusted.
    trust(&mut c, &pid, true).await.unwrap();
    c.until("project.changed").await.unwrap();
    c.call::<ProjectRemove>(ProjectRemoveParams {
        project_id: pid.clone(),
        idempotency_key: None,
    })
    .await
    .unwrap();
    let events = c.until("project.changed").await.unwrap();
    assert!(events.iter().any(|e| matches!(
        &e.payload,
        EventPayload::ProjectChanged(d) if d.removed && d.reason == Some(ProjectChangeReason::Removed)
    )));
    assert!(!add(&mut c, &root.root()).await.trusted);

    let err = trust(&mut c, &ac_protocol::ProjectId::generate(), true)
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::NOT_FOUND);
}

#[tokio::test(start_paused = true)]
async fn read_can_preview_and_neither_read_nor_operate_can_trust() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut admin = ts.client().await.unwrap();
    let p = add(&mut admin, &root.root()).await;

    let mut read = token_client(&ts, &mut admin, vec![Scope::Read]).await;
    assert_eq!(preview(&mut read, &p.id).await.agents.len(), 1);
    let err = trust(&mut read, &p.id, true).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::FORBIDDEN);
    assert_eq!(
        err.rpc().unwrap().data.clone().unwrap().required_scope,
        Some(Scope::Admin)
    );

    let mut op = token_client(&ts, &mut admin, vec![Scope::Read, Scope::Operate]).await;
    let err = trust(&mut op, &p.id, true).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::FORBIDDEN);

    let listed = admin
        .call::<ProjectList>(ProjectListParams {})
        .await
        .unwrap()
        .projects;
    assert!(listed.iter().all(|x| !x.trusted));

    let mut full = token_client(&ts, &mut admin, vec![Scope::Admin]).await;
    assert!(trust(&mut full, &p.id, true).await.unwrap().trusted);
}

#[tokio::test(start_paused = true)]
async fn trust_honours_its_idempotency_key() {
    let root = Root::new();
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    assert!(!p.local_config);
    let call = |trusted: bool| ProjectTrustParams {
        project_id: p.id.clone(),
        trusted,
        digest: None,
        idempotency_key: Some("trust-once".into()),
    };
    let first = c.call::<ProjectTrust>(call(true)).await.unwrap();
    assert!(first.project.trusted);
    // Withdrawn meanwhile; the repeat returns the first result, unchanged.
    trust(&mut c, &p.id, false).await.unwrap();
    let again = c.call::<ProjectTrust>(call(true)).await.unwrap();
    assert_eq!(again, first);
    let listed = c
        .call::<ProjectList>(ProjectListParams {})
        .await
        .unwrap()
        .projects;
    assert!(!listed.iter().find(|x| x.id == p.id).unwrap().trusted);
    let err = c.call::<ProjectTrust>(call(false)).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::INVALID_PARAMS);
}

#[tokio::test(start_paused = true)]
async fn project_agents_are_listed_with_their_project_only_and_take_the_place_of_the_same_id() {
    let a = Root::new();
    a.agent("helper", &mock_agent_file("Helper"));
    a.agent("reviewer", &mock_agent_file("Project reviewer"));
    let b = Root::new();
    b.agent("other", &mock_agent_file("Other"));
    let mut reviewer = AgentDefinition::new("reviewer", "mock", "User reviewer");
    reviewer.origin = AgentOrigin::User;
    let ts = TestServer::builder()
        .mock_agent("mock", json!({}))
        .agent(reviewer)
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let pa = add(&mut c, &a.root()).await;
    let pb = add(&mut c, &b.root()).await;
    trust(&mut c, &pa.id, true).await.unwrap();

    let in_a = agents(&mut c, Some(&pa.id)).await;
    assert_eq!(ids(&in_a), vec!["mock", "reviewer", "helper"]);
    let origins: Vec<_> = in_a.iter().map(|x| x.origin.clone().unwrap()).collect();
    assert_eq!(
        origins,
        vec![
            AgentOrigin::BuiltIn,
            AgentOrigin::Project,
            AgentOrigin::Project
        ]
    );
    assert_eq!(in_a[1].name, "Project reviewer");

    // Untrusted B adds nothing; no project and the feed are unchanged.
    let in_b = agents(&mut c, Some(&pb.id)).await;
    assert_eq!(ids(&in_b), vec!["mock", "reviewer"]);
    assert_eq!(in_b[1].name, "User reviewer");
    assert_eq!(in_b[1].origin, Some(AgentOrigin::User));
    let none = agents(&mut c, None).await;
    assert_eq!(ids(&none), vec!["mock", "reviewer"]);
    assert!(none.iter().all(|x| x.origin.is_some()));

    // Probing with the project finds the project's agent.
    let probed = c
        .call::<AgentProbe>(AgentProbeParams {
            machine_id: None,
            agent_id: AgentId::from("helper"),
            project_id: Some(pa.id.clone()),
        })
        .await
        .unwrap()
        .agent;
    assert_eq!(probed.origin, Some(AgentOrigin::Project));
    assert_eq!(
        probed.availability,
        ac_protocol::model::Availability::Available
    );
    // The probe result is kept while the file is unchanged.
    let again = agents(&mut c, Some(&pa.id)).await;
    assert_eq!(
        again[2].availability,
        ac_protocol::model::Availability::Available
    );

    // Withdrawn: gone at once.
    trust(&mut c, &pa.id, false).await.unwrap();
    assert_eq!(
        ids(&agents(&mut c, Some(&pa.id)).await),
        vec!["mock", "reviewer"]
    );
}
