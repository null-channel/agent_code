//! Projectless conversations stay text only across RPCs and restarts.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use ac_protocol::{ErrorCode, SessionId};
use ac_server::config::ServerConfig;
use ac_server::testing::TestServer;
use ac_store::Store;
use serde_json::json;

const GROUP: &str = "prj_questions";

async fn server(dir: &tempfile::TempDir, enabled: bool) -> TestServer {
    let caps = json!({
        "permission_modes": ["questions"],
        "images": false,
        "fork": false,
        "mcp_passthrough": false,
        "subagents": false,
    });
    let mut b = TestServer::builder()
        .store(Store::open(dir.path().join("db")).await.unwrap())
        .server_config(ServerConfig {
            data_dir: dir.path().display().to_string(),
            workflow_editor: true,
            workflows: serde_json::from_value(json!({"hooks":[{"on":["manual"],"archive":true}]}))
                .unwrap(),
            ..Default::default()
        })
        .mock_agent("chat", json!({"capabilities":caps}))
        .mock_agent("old", json!({}));
    if enabled {
        b = b.question_drivers(vec![ac_driver_api::MOCK_KIND.into()]);
    }
    b.start().await.unwrap()
}

#[tokio::test]
async fn questions_are_not_a_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let ts = server(&dir, true).await;
    let mut c = ts.client().await.unwrap();
    let create = json!({"project_id":GROUP,"agent_id":"chat","workspace":{"mode":"questions"}});
    let projects = c.request("project/list", json!({})).await.unwrap();
    let agents = c
        .request("agent/list", json!({"project_id":GROUP}))
        .await
        .unwrap();
    assert!(
        agents["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "chat")
    );
    let mut mismatched = create.clone();
    mismatched["project_id"] = json!(ts.project.id);
    assert!(c.request("session/create", mismatched).await.is_err());
    let mut old = create.clone();
    old["agent_id"] = json!("old");
    assert!(c.request("session/create", old).await.is_err());
    let mut unsafe_config = create.clone();
    unsafe_config["config"] = json!({"permission_mode":"full_access","auto_push":true});
    assert!(c.request("session/create", unsafe_config).await.is_err());
    let result = c.request("session/create", create).await.unwrap();
    assert_eq!(result["session"]["workspace"], json!({"mode":"questions"}));
    assert_eq!(
        c.request("project/list", json!({})).await.unwrap(),
        projects
    );
    let sid = SessionId::parse(result["session"]["id"].as_str().unwrap()).unwrap();
    let target = json!({"session_id":sid});
    let settings = c.request("workflow/get", json!({})).await.unwrap();
    let run = json!({"revision":settings["revision"],"session_id":sid,"index":0,"ticket":0});
    let err = c.request("workflow/run", run).await.unwrap_err();
    assert!(
        err.rpc().unwrap().message.contains("workflow unavailable"),
        "{err}"
    );
    for (method, params) in [
        ("project/trust", json!({"project_id":GROUP,"trusted":true})),
        ("fs/list", json!({"project_id":GROUP})),
        ("fs/read", json!({"session_id":sid,"path":"foo"})),
        (
            "fs/search",
            json!({"session_id":sid,"kind":"files","query":"foo"}),
        ),
        ("workspace/status", target.clone()),
        ("workspace/diff", target.clone()),
        ("workspace/push", target.clone()),
        (
            "session/set_config",
            json!({"session_id":sid,"key":"permission_mode","value":"full_access"}),
        ),
        (
            "session/set_config",
            json!({"session_id":sid,"key":"auto_push","value":true}),
        ),
    ] {
        let err = c.request(method, params).await.unwrap_err();
        assert_eq!(
            err.rpc().unwrap().code,
            ErrorCode::UNSUPPORTED,
            "{method}: {err}"
        );
    }
    for method in ["turn/start", "turn/steer"] {
        let err = c
            .request(
                method,
                json!({"session_id":sid,"input":[{"type":"file","path":"secret"}]}),
            )
            .await
            .unwrap_err();
        assert!(err.rpc().unwrap().message.contains("only text"), "{err}");
    }
    common::subscribe(&mut c, &sid, None).await;
    common::run_turn(&mut c, &sid, "a question").await;
    ts.server.shutdown().await;
    let ts = server(&dir, true).await;
    let mut c = ts.client().await.unwrap();
    common::subscribe(&mut c, &sid, None).await;
    common::run_turn(&mut c, &sid, "a follow-up").await;
    ts.server.shutdown().await;

    // If the capability goes away, never resume as an ordinary session.
    let ts = server(&dir, false).await;
    let mut c = ts.client().await.unwrap();
    assert_eq!(
        c.request("agent/list", json!({"project_id":GROUP}))
            .await
            .unwrap()["agents"],
        json!([])
    );
    let err = c
        .request(
            "turn/start",
            json!({"session_id":sid,"input":[{"type":"text","text":"hello"}]}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::UNSUPPORTED);
}
