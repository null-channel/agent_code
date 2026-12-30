//! Exercise the whole request flow through a worker, with a scripted model
//! and a supervisor recording which resources were actually passed.
use ac_llm::Catalog;
use ac_protocol::{Timestamp, events::EventPayload, model::RequestBody};
use ac_server::{
    PeerInfo,
    config::{ConfigPaths, load},
    launch::ServerSetup,
    testing::TestClient,
};
use ac_store::Store;
use axum::{
    Json, Router,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

async fn model(Json(body): Json<Value>) -> impl axum::response::IntoResponse {
    let last = body["messages"].as_array().unwrap().last().unwrap();
    let (delta, reason) = if last["role"] == "user" && body.get("tools").is_some() {
        assert!(
            body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["function"]["name"] == "request_access")
        );
        let args = json!({"kind":"domain","resource":"docs.example.org","reason":"Read reference material"});
        (
            json!({"tool_calls":[{
                "id":"access_1","type":"function","index":0,
                "function":{"name":"request_access","arguments":args.to_string()}
            }]}),
            "tool_calls",
        )
    } else {
        (json!({"content":"done"}), "stop")
    };
    let event = json!({"choices":[{"index":0,"delta":delta,"finish_reason":reason}]});
    (
        [("content-type", "text/event-stream")],
        format!("data: {event}\n\ndata: [DONE]\n\n"),
    )
}

async fn create(client: &mut TestClient) -> Value {
    client
        .request(
            "session/create",
            json!({
                "project_id":"prj_access","agent_id":"native","config":{"model":"desk/mock"}
            }),
        )
        .await
        .unwrap()["session"]["id"]
        .clone()
}

async fn ask(client: &mut TestClient, sid: &Value) -> Value {
    client
        .request("session/subscribe", json!({"session_id":sid}))
        .await
        .unwrap();
    client
        .request(
            "turn/start",
            json!({"session_id":sid,"input":[{"type":"text","text":"Find the docs"}]}),
        )
        .await
        .unwrap();
    let events = client.until("request.opened").await.unwrap();
    let EventPayload::RequestOpened(r) = &events.last().unwrap().payload else {
        panic!("missing request")
    };
    let RequestBody::Permission(p) = &r.request.body else {
        panic!("expected permission")
    };
    assert!(p.permission.title.contains("docs.example.org"));
    assert_eq!(
        p.permission
            .options
            .iter()
            .map(|o| o.id.as_str())
            .collect::<Vec<_>>(),
        ["access.deny", "access.temporary", "access.project"]
    );
    json!({"session_id":sid,"request_id":r.request.id})
}

async fn answer(client: &mut TestClient, mut params: Value, id: &str, note: Option<&str>) {
    params["resolution"] = json!({"type":"option","option_id":id,"note":note});
    client
        .request("request/respond", params.clone())
        .await
        .unwrap();
    client.until("turn.completed").await.unwrap();
    assert!(client.request("request/respond", params).await.is_err());
}

fn launches(work: &Path) -> Vec<bool> {
    fs::read_to_string(work.join("launches"))
        .unwrap()
        .lines()
        .map(|line| line.contains("docs.example.org"))
        .collect()
}

#[tokio::test]
async fn approval_relaunches_only_the_intended_worker() {
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("work");
    fs::create_dir(&work).unwrap();
    let binary = tmp.path().join("fake-nono");
    fs::write(
        &binary,
        r#"#!/bin/sh
set -eu
printf '%s\n' "$_AGENTCODE_SANDBOX_PLAN" >> launches
while [ "$1" != "--" ]; do shift; done
shift
exec "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = Router::new()
        .route(
            "/v1/models",
            get(|| async { Json(json!({"data":[{"id":"mock"}]})) }),
        )
        .route("/v1/chat/completions", post(model));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let paths = ConfigPaths {
        config_dir: tmp.path().join("config"),
        data_dir: tmp.path().join("data"),
    };
    fs::create_dir(&paths.config_dir).unwrap();
    fs::write(
        paths.config_file(),
        format!(
            r#"
[server]
telemetry_endpoint = ""
[nono.projects.prj_access]
profile='review'
agents=['native']
[providers.desk]
kind='openai_compatible'
base_url='http://{addr}/v1'
"#
        ),
    )
    .unwrap();
    let cfg = load(paths.clone()).unwrap();
    let zone = cfg.server.usage_time_zone.resolve();
    let store = Store::open_in_memory().await.unwrap();
    let project =
        json!({"id":"prj_access","name":"example","root":work,"created_at":Timestamp::now()});
    store
        .insert_project(serde_json::from_value(project).unwrap())
        .await
        .unwrap();
    let d = super::super::registry::assemble_with_executable(
        &cfg,
        &Catalog::bundled().unwrap(),
        &paths.data_dir.join("native"),
        false,
        || Ok(binary.clone()),
    )
    .unwrap();
    let mut setup = ServerSetup::new(cfg, store, d.registry, zone);
    setup.default_agents = d.default_agents;
    setup.nono_drivers = d.nono_drivers;
    setup.project_drivers = Some(d.project_drivers);
    let server = setup.start().await.unwrap().server;
    let mut c = TestClient::new(server.connect(PeerInfo::trusted_local()));
    c.initialize(None).await.unwrap();
    let first = create(&mut c).await;
    let deny = ask(&mut c, &first).await;
    answer(&mut c, deny, "access.deny", None).await;
    assert_eq!(launches(&work), [false]);

    let second = create(&mut c).await;
    let grant = ask(&mut c, &second).await;
    let token = c
        .request(
            "auth/token/create",
            json!({"name":"operator","scopes":["read","operate"]}),
        )
        .await
        .unwrap();
    let mut operator = TestClient::new(server.connect(PeerInfo::network(None)));
    operator.initialize(token["secret"].as_str()).await.unwrap();
    for id in ["access.temporary", "access.project"] {
        let mut params = grant.clone();
        params["resolution"] = json!({"type":"option","option_id":id});
        let err = operator
            .request("request/respond", params)
            .await
            .unwrap_err();
        assert_eq!(err.rpc().unwrap().code, ac_protocol::ErrorCode::FORBIDDEN);
    }
    let mut invalid = grant.clone();
    invalid["resolution"] =
        json!({"type":"option","option_id":"access.temporary","note":"minutes=0"});
    assert!(c.request("request/respond", invalid).await.is_err());
    answer(&mut c, grant, "access.temporary", Some("minutes=5")).await;
    let third = create(&mut c).await;
    assert_eq!(launches(&work), [false, false, true, false]);
    let file = paths.config_dir.join("nono-grants/prj_access.json");
    assert!(!file.exists());
    let persist = ask(&mut c, &third).await;
    answer(&mut c, persist, "access.project", None).await;
    create(&mut c).await;
    assert_eq!(launches(&work), [false, false, true, false, true, true]);
    assert!(
        fs::read_to_string(file)
            .unwrap()
            .contains("docs.example.org")
    );
    server.shutdown().await;
}
