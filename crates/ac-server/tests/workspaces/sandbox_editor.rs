//! Exercise daemon-local sandbox configuration through the real RPC boundary.
#![allow(clippy::unwrap_used)]
use std::fs;
use std::path::Path;

use ac_protocol::ErrorCode;
use ac_server::{PeerInfo, ServerConfig, testing::TestServer};
use serde_json::json;

async fn server(dir: &Path) -> TestServer {
    TestServer::builder()
        .server_config(ServerConfig {
            workflow_editor: true,
            config_dir: dir.display().to_string(),
            ..ServerConfig::default()
        })
        .start()
        .await
        .unwrap()
}

const GET: &str = "project/sandbox/get";
const SET: &str = "project/sandbox/set";

#[tokio::test]
async fn saves_only_an_existing_local_project_and_preserves_other_policies() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("agentcode");
    let profiles = tmp.path().join("nono/profiles");
    fs::create_dir_all(&profiles).unwrap();
    fs::write(
        profiles.join("review.json"),
        r#"{"workdir":{"access":"read"}}"#,
    )
    .unwrap();
    fs::write(
        profiles.join("invalid.json"),
        r#"{"unsupported":"sensitive"}"#,
    )
    .unwrap();
    let ts = server(&dir).await;
    let mut c = ts.client().await.unwrap();
    let id = &ts.project.id;
    let params = json!({"project_id":id});
    assert!(
        c.request(GET, json!({"project_id":"prj_unknown"}))
            .await
            .is_err()
    );
    let initial = c.request(GET, params.clone()).await.unwrap();
    assert!(initial["active"].is_null());
    assert_eq!(initial["builtin_default"], true);
    let set = |name: &str| json!({"project_id":id,"revision":initial["revision"],"change":{"profile":{"name":name,"vault_endpoints":[]}}});
    for name in ["../unsafe", "missing", "invalid"] {
        let err = c.request(SET, set(name)).await.unwrap_err();
        assert!(!err.to_string().contains("sensitive"));
    }
    let mut missing = set("review");
    missing["change"]["profile"]["vault_endpoints"] = json!(["desk:GET:/items"]);
    assert!(c.request(SET, missing).await.is_err());
    let path = dir.join("config.toml");
    assert!(!path.exists());
    let saved = c.request(SET, set("review")).await.unwrap();
    assert_eq!(saved["saved"], "review");
    assert_eq!(saved["restart_required"], true);
    assert!(saved["active"].is_null());
    assert_eq!(c.request(GET, params.clone()).await.unwrap(), saved);
    assert_eq!(
        c.request(SET, set("default"))
            .await
            .unwrap_err()
            .rpc()
            .unwrap()
            .code,
        ErrorCode::CONFLICT
    );
    assert!(c.request("project/remove", params.clone()).await.is_err());
    let extra = "# keep this\n[nono.projects.prj_other]\nprofile='other'\n";
    fs::write(&path,format!("[nono.projects.{id}]\nprofile='review'\nagents=[]\ncredentials=['desk']\nallow_endpoints=['desk:GET:/items']\n{extra}")).unwrap();
    let mut change = set("default");
    change["revision"] = saved["revision"].clone();
    assert!(c.request(SET, change.clone()).await.is_err());
    let now = c.request(GET, params.clone()).await.unwrap();
    change["revision"] = now["revision"].clone();
    let next = c.request(SET, change).await.unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(extra));
    assert!(text.contains("agents=[]"));
    assert!(text.contains("allow_endpoints=['desk:GET:/items']"));
    let off = c
        .request(
            SET,
            json!({"project_id":id,"revision":next["revision"],"change":"disable"}),
        )
        .await
        .unwrap();
    assert_eq!(off["restart_required"], false);
    assert!(fs::read_to_string(path).unwrap().contains(extra));
}

#[tokio::test]
async fn admin_only_and_no_secret_input_over_plain_remote_connections() {
    let tmp = tempfile::tempdir().unwrap();
    let ts = server(tmp.path()).await;
    let mut admin = ts.client().await.unwrap();
    for scopes in [json!(["read", "operate"]), json!(["read", "admin"])] {
        let token = admin
            .request(
                "auth/token/create",
                json!({"name":"client","scopes":scopes}),
            )
            .await
            .unwrap();
        let mut other = ts.raw_client(PeerInfo::network(None));
        other.initialize(token["secret"].as_str()).await.unwrap();
        if scopes[1] == "operate" {
            for method in [GET, SET, "secrets/get", "secrets/set"] {
                let error = other.request(method, json!({})).await.unwrap_err();
                assert_eq!(error.rpc().unwrap().code, ErrorCode::FORBIDDEN);
            }
        } else {
            assert_eq!(
                other.request("secrets/get", json!({})).await.unwrap()["allow_entry"],
                false
            );
            let error = other
                .request(
                    "secrets/set",
                    json!({"change":{"kind":"put","value":"sensitive"}}),
                )
                .await
                .unwrap_err();
            assert!(error.rpc().unwrap().message.contains("TLS"));
            assert!(!error.to_string().contains("sensitive"));
        }
    }
    assert!(admin.request("secrets/set",json!({"revision":"","change":{"kind":"assign","project_id":"prj_other","organization":"Group"}})).await.is_err());
    assert!(!tmp.path().join("secrets.v1").exists());
}
