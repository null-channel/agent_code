//! Settings through JSON-RPC, real native driver, synthetic local model server.
use ac_llm::Catalog;
use ac_protocol::ErrorCode;
use ac_server::config::{ConfigPaths, load};
use ac_server::launch::ServerSetup;
use ac_server::testing::TestClient;
use ac_server::{PeerInfo, Server};
use ac_store::Store;
use axum::{
    Json, Router,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio::sync::mpsc;

async fn start(root: &Path) -> (Server, TestClient) {
    start_with_agents(root, true).await
}

async fn start_with_agents(root: &Path, register_agents: bool) -> (Server, TestClient) {
    let config = load(ConfigPaths {
        config_dir: root.into(),
        data_dir: root.join("data"),
    })
    .unwrap();
    let zone = config.server.usage_time_zone.resolve();
    let drivers = super::registry::assemble(
        &config,
        &Catalog::bundled().unwrap(),
        &root.join("native"),
        false,
    )
    .unwrap();
    let mut setup = ServerSetup::new(
        config,
        Store::open_in_memory().await.unwrap(),
        drivers.registry,
        zone,
    );
    // Credential lifecycle tests have no agents so no provider can be probed.
    if register_agents {
        setup.default_agents = drivers.default_agents;
    }
    setup.local_models = Some(drivers.project_drivers.clone());
    setup.project_drivers = Some(drivers.project_drivers);
    setup.rule_enforcing = drivers.rule_enforcing;
    let server = setup.start().await.unwrap().server;
    let mut c = TestClient::new(server.connect(PeerInfo::trusted_local()));
    c.initialize(None).await.unwrap();
    (server, c)
}

async fn settings(c: &mut TestClient) -> Value {
    c.request("localModels/get", json!({})).await.unwrap()
}

fn provider(url: &str) -> Value {
    json!({"id":"desk","base_url":url,"auth":false,"stream_usage":false})
}

fn agent() -> Value {
    json!({
        "id":"nullius", "name":"Nullius", "provider":"desk", "model":"family/coder:small",
        "titles":false, "permission_mode":"ask", "instructions":"Use the local tools.",
        "max_model_calls":4, "max_output_tokens":500, "context_tokens":12288,
        "tools":["read"]
    })
}

#[tokio::test]
async fn settings_are_admin_only_redacted_and_conflict_checked() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.toml");
    let initial = r#"# keep this
[server]
name = 'desk' # keep this too
[providers.managed]
kind = "openai_compatible"
base_url = "http://127.0.0.1:1/v1"
headers = { "x-secret" = "never-return-this" }
[providers.bad]
kind = "not-supported"
[agents.existing]
driver = "native"
model = "managed/chat"
"#;
    std::fs::write(&path, initial).unwrap();
    let (s, mut c) = start(temp.path()).await;
    let token = c
        .request(
            "auth/token/create",
            json!({"name":"reader","scopes":["read","operate"]}),
        )
        .await
        .unwrap();
    let mut reader = TestClient::new(s.connect(PeerInfo::network(None)));
    reader.initialize(token["secret"].as_str()).await.unwrap();
    for method in [
        "get",
        "test",
        "setProvider",
        "setCloud",
        "removeProvider",
        "setAgent",
        "removeAgent",
    ] {
        let err = reader
            .request(&format!("localModels/{method}"), json!({}))
            .await
            .unwrap_err();
        assert_eq!(err.rpc().unwrap().code, ErrorCode::FORBIDDEN);
    }
    let snapshot = settings(&mut c).await;
    assert!(!snapshot.to_string().contains("never-return-this"));
    assert_eq!(snapshot["providers"][0]["readonly"], true);
    let rev = &snapshot["revision"];
    for url in [
        "file:///tmp/bad",
        "http://user:secret@localhost:1/v1",
        "http://localhost?api_key=secret",
    ] {
        assert!(
            c.request(
                "localModels/setProvider",
                json!({"revision":rev,"provider":provider(url)})
            )
            .await
            .is_err()
        );
    }
    assert!(
        c.request(
            "localModels/removeProvider",
            json!({"revision":rev,"id":"managed"})
        )
        .await
        .is_err()
    );
    let (url, _) = endpoint().await;
    let change = json!({"revision":rev,"provider":provider(&url)});
    let next = c
        .request("localModels/setProvider", change.clone())
        .await
        .unwrap();
    assert_eq!(
        c.request("localModels/setProvider", change)
            .await
            .unwrap_err()
            .rpc()
            .unwrap()
            .code,
        ErrorCode::CONFLICT
    );
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains(initial), "{saved}");
    let mut duplicate = agent();
    duplicate["id"] = json!("existing");
    assert!(
        c.request(
            "localModels/setAgent",
            json!({"revision":next["revision"],"agent":duplicate})
        )
        .await
        .is_err()
    );
    std::fs::write(&path, initial).unwrap();
    assert_eq!(
        c.request(
            "localModels/setAgent",
            json!({"revision":next["revision"],"agent":agent()})
        )
        .await
        .unwrap_err()
        .rpc()
        .unwrap()
        .code,
        ErrorCode::CONFLICT
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);
    s.shutdown().await;
}

async fn endpoint() -> (String, mpsc::UnboundedReceiver<Value>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let models = get(|| async { Json(json!({"data":[{"id":"family/coder:small"}]})) });
    let chat = post(move |Json(body): Json<Value>| async move {
        let followup = body["messages"].as_array().unwrap().last().unwrap()["role"] == "tool";
        let _ = tx.send(body);
        let (delta, reason) = if followup {
            (json!({"content":"Read complete."}), "stop")
        } else {
            let call = json!({
                "index":0, "id":"read_1", "type":"function",
                "function":{"name":"read","arguments":r#"{"path":"notes.txt"}"#}
            });
            (json!({"tool_calls":[call]}), "tool_calls")
        };
        let chunk = json!({"choices":[{"index":0,"delta":delta,"finish_reason":reason}]});
        (
            [("content-type", "text/event-stream")],
            format!("data: {chunk}\n\ndata: [DONE]\n\n"),
        )
    });
    let app = Router::new()
        .route("/v1/models", models)
        .route("/v1/chat/completions", chat);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}/v1"), rx)
}

#[tokio::test]
async fn local_agent_loads_live_reads_a_file_and_survives_restart() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("notes.txt"), "synthetic-local-value").unwrap();
    let (url, mut requests) = endpoint().await;
    std::fs::write(
        root.join("config.toml"),
        "[mcp.local]\ncommand=['never-start']\n[providers.broken]\nkind='unknown'\n",
    )
    .unwrap();
    let (s, mut c) = start(root).await;
    let initial = settings(&mut c).await;
    assert!(
        initial["tools"]
            .as_array()
            .unwrap()
            .contains(&json!("read"))
    );
    let p = provider(&url);
    let tested = c
        .request("localModels/test", json!({"provider":p}))
        .await
        .unwrap();
    assert_eq!(tested["models"], json!(["family/coder:small"]));
    let saved = c
        .request(
            "localModels/setProvider",
            json!({"revision":initial["revision"],"provider":p}),
        )
        .await
        .unwrap();
    let created = c
        .request(
            "localModels/setAgent",
            json!({"revision":saved["revision"],"agent":agent()}),
        )
        .await
        .unwrap();
    assert_eq!(created["agents"], json!([agent()]));
    assert!(
        c.request(
            "localModels/removeProvider",
            json!({"revision":created["revision"],"id":"desk"})
        )
        .await
        .is_err()
    );
    let probe = c
        .request("agent/probe", json!({"agent_id":"nullius"}))
        .await
        .unwrap();
    assert_eq!(probe["agent"]["models"][0]["id"], "desk/family/coder:small");
    assert_eq!(probe["agent"]["models"][0]["default"], true);
    let added = c
        .request("project/add", json!({"root":project}))
        .await
        .unwrap();
    // A trusted project cannot reroute this agent to a different provider.
    std::fs::create_dir(project.join(".agentcode")).unwrap();
    std::fs::write(
        project.join(".agentcode/config.toml"),
        "[agents.nullius]\ndriver = 'native'\nmodel = 'other/chat'\n",
    )
    .unwrap();
    c.request(
        "project/trust",
        json!({"project_id":added["project"]["id"],"trusted":true}),
    )
    .await
    .unwrap();
    let params = json!({"project_id":added["project"]["id"],"agent_id":"nullius"});
    let session = c.request("session/create", params.clone()).await.unwrap();
    let sid = &session["session"]["id"];
    // Editing an endpoint affects future opens, never an open conversation.
    let (new_url, mut replacement) = endpoint().await;
    c.request(
        "localModels/setProvider",
        json!({"revision":created["revision"],"provider":provider(&new_url)}),
    )
    .await
    .unwrap();
    complete_turn(&mut c, sid).await;
    let request = requests.try_recv().unwrap();

    assert_eq!(request["model"], "family/coder:small");
    assert_eq!(request["max_tokens"], 500);
    assert_eq!(request["tools"].as_array().unwrap().len(), 1);
    assert_eq!(request["tools"][0]["function"]["name"], "read");
    assert!(request.to_string().contains("Use the local tools."));
    assert!(
        requests
            .try_recv()
            .unwrap()
            .to_string()
            .contains("synthetic-local-value")
    );
    let newer = c.request("session/create", params).await.unwrap();
    complete_turn(&mut c, &newer["session"]["id"]).await;
    assert_eq!(
        replacement.try_recv().unwrap()["model"],
        "family/coder:small"
    );
    assert!(
        replacement
            .try_recv()
            .unwrap()
            .to_string()
            .contains("synthetic-local-value")
    );
    s.shutdown().await;
    let (s, mut c) = start(root).await;
    let loaded = settings(&mut c).await;
    assert_eq!(loaded["agents"], created["agents"]);
    let listed = c.request("agent/list", json!({})).await.unwrap();
    assert!(
        listed["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["name"] == "Nullius")
    );
    assert_eq!(loaded["mcp_servers"], json!(["local"]));
    let mut updated = agent();
    updated["tools"] = json!([]);
    updated["mcp"] = json!(["local"]);
    let edited = c
        .request(
            "localModels/setAgent",
            json!({"revision":loaded["revision"],"agent":updated}),
        )
        .await
        .unwrap();
    assert_eq!(edited["agents"][0], updated);
    let after = c
        .request(
            "localModels/removeAgent",
            json!({"revision":edited["revision"],"id":"nullius"}),
        )
        .await
        .unwrap();
    assert_eq!(after["agents"], json!([]));
    let empty = c
        .request(
            "localModels/removeProvider",
            json!({"revision":after["revision"],"id":"desk"}),
        )
        .await
        .unwrap();
    assert_eq!(empty["providers"], json!([]));
    s.shutdown().await;
}

pub(super) async fn complete_turn(c: &mut TestClient, sid: &Value) {
    c.request("session/subscribe", json!({"session_id":sid}))
        .await
        .unwrap();
    c.request(
        "turn/start",
        json!({"session_id":sid,"input":[{"type":"text","text":"Read notes.txt"}]}),
    )
    .await
    .unwrap();
    let events = tokio::time::timeout(Duration::from_secs(10), c.until("turn.completed"))
        .await
        .unwrap()
        .unwrap();
    let ac_protocol::events::EventPayload::TurnCompleted(done) = &events.last().unwrap().payload
    else {
        panic!("missing turn verdict");
    };
    assert_eq!(done.turn.status, ac_protocol::model::TurnStatus::Completed);
}

#[path = "prompt_models_tests.rs"]
mod prompt_models;
