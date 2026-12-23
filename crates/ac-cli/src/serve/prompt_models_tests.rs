//! Provider configuration, live discovery and prompt routing through JSON-RPC.
use super::*;
use ac_agent::NATIVE_KIND;
use std::path::PathBuf;

fn key_file(root: &Path, kind: &str) -> PathBuf {
    let text = std::fs::read_to_string(root.join("config.toml")).unwrap();
    assert!(!text.contains("synthetic-key"));
    let config: toml::Table = toml::from_str(&text).unwrap();
    let cfg = &config["providers"][kind];
    assert_eq!(cfg["kind"].as_str(), Some(kind));
    let path = PathBuf::from(cfg["api_key"]["file"].as_str().unwrap());
    assert_eq!(path.parent().unwrap(), root.canonicalize().unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    path
}

#[tokio::test]
async fn private_api_keys_persist_rotate_and_disconnect_without_touching_app_logins() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (s, mut c) = start_with_agents(root, false).await;
    let mut state = settings(&mut c).await;
    assert_eq!(state["allow_key_entry"], true);
    let token = c
        .request(
            "auth/token/create",
            json!({"name":"admin","scopes":["admin","read","operate"]}),
        )
        .await
        .unwrap();
    let mut remote = TestClient::new(s.connect(PeerInfo::network(Some("192.0.2.9:9000".into()))));
    remote.initialize(token["secret"].as_str()).await.unwrap();
    assert_eq!(settings(&mut remote).await["allow_key_entry"], false);
    let denied = remote.request("localModels/setCloud", json!({
        "revision":state["revision"], "kind":"openai", "enabled":true, "api_key":"synthetic-key"
    })).await.unwrap_err();
    assert!(!denied.rpc().unwrap().message.contains("synthetic-key"));
    assert!(!root.join("config.toml").exists());
    for kind in ["openai", "anthropic"] {
        state = c.request("localModels/setCloud", json!({
            "revision":state["revision"], "kind":kind, "enabled":true, "api_key":"synthetic-key"
        })).await.unwrap();
        let file = key_file(root, kind);
        assert_eq!(std::fs::read_to_string(file).unwrap(), "synthetic-key");
        assert!(!state.to_string().contains("synthetic-key"));
        assert!(!state.to_string().contains(".agentcode-settings"));
        assert_eq!(state["agents"], json!([]));
    }
    s.shutdown().await;
    let (s, mut c) = start_with_agents(root, false).await;
    let mut state = settings(&mut c).await;
    for kind in ["openai", "anthropic"] {
        assert!(
            state["cloud"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["kind"] == kind && p["managed"] == kind)
        );
        let old = key_file(root, kind);
        state = c.request("localModels/setCloud", json!({
            "revision":state["revision"], "kind":kind, "enabled":true, "api_key":"synthetic-key-2"
        })).await.unwrap();
        assert!(!old.exists());
        let new = key_file(root, kind);
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "synthetic-key-2");
        state = c
            .request(
                "localModels/setCloud",
                json!({
                    "revision":state["revision"], "kind":kind, "enabled":false
                }),
            )
            .await
            .unwrap();
        assert!(!new.exists());
    }
    assert!(
        state["cloud"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["configured"] == json!([]))
    );
    s.shutdown().await;
}

async fn builtin(c: &mut TestClient, params: Value) -> Value {
    let response = c.request("agent/list", params).await.unwrap();
    response["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == NATIVE_KIND)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn built_in_model_picker_refreshes_in_trusted_projects_and_routes_each_turn() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("notes.txt"), "example").unwrap();
    let (s, mut c) = start(root).await;
    let initial = builtin(&mut c, json!({})).await;
    assert_eq!(initial["name"], "Nullius");
    assert_eq!(initial["config"][0]["kind"], "text");
    let empty = c
        .request("agent/probe", json!({"agent_id":NATIVE_KIND}))
        .await
        .unwrap();
    assert!(
        empty["agent"]["probe"]["message"]
            .as_str()
            .unwrap()
            .contains("Model Servers")
    );
    let added = c
        .request("project/add", json!({"root":project}))
        .await
        .unwrap();
    let pid = &added["project"]["id"];
    c.request("project/trust", json!({"project_id":pid,"trusted":true}))
        .await
        .unwrap();
    let (url, mut desk) = endpoint().await;
    let (other_url, mut lan) = endpoint().await;
    let mut state = settings(&mut c).await;
    for (id, url) in [("desk", url), ("lan", other_url)] {
        let mut p = provider(&url);
        p["id"] = json!(id);
        state = c
            .request(
                "localModels/setProvider",
                json!({"revision":state["revision"],"provider":p}),
            )
            .await
            .unwrap();
    }
    assert_eq!(state["agents"], json!([]));
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let listed = builtin(&mut c, json!({"project_id": pid})).await;
            if listed["models"]
                .as_array()
                .is_some_and(|models| models.len() == 2)
            {
                assert_eq!(listed["models"][0]["id"], "desk/family/coder:small");
                assert_eq!(listed["models"][1]["id"], "lan/family/coder:small");
                assert_eq!(listed["models"][0]["default"], false);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        c.request(
            "session/create",
            json!({"project_id":pid,"agent_id":NATIVE_KIND})
        )
        .await
        .is_err()
    );
    let session = c
        .request(
            "session/create",
            json!({
                "project_id":pid,"agent_id":NATIVE_KIND,"config":{"model":"desk/family/coder:small"}
            }),
        )
        .await
        .unwrap();
    let sid = &session["session"]["id"];
    complete_turn(&mut c, sid).await;
    assert_eq!(desk.try_recv().unwrap()["max_tokens"], 1024);
    assert!(lan.try_recv().is_err());
    c.request(
        "session/set_config",
        json!({"session_id":sid,"key":"model","value":"lan/family/coder:small"}),
    )
    .await
    .unwrap();
    complete_turn(&mut c, sid).await;
    assert_eq!(lan.try_recv().unwrap()["model"], "family/coder:small");
    s.shutdown().await;
}
