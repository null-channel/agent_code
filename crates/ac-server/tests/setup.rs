//! The entry point: a ready server from configuration, with built-in
//! agents, a persisted server id, and telemetry wired in.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use ac_driver_api::{DriverRegistry, MockDriver};
use ac_protocol::SessionId;
use ac_server::PeerInfo;
use ac_server::config::{ConfigPaths, DefaultAgent, LoadedConfig, load};
use ac_server::launch::{ServerSetup, Started};
use ac_server::services::usage::LocalZone;
use ac_server::testing::TestClient;
use ac_telemetry::EnvOverride;
use common::*;
use serde_json::{Value, json};

struct Env {
    _tmp: tempfile::TempDir,
    paths: ConfigPaths,
    project: std::path::PathBuf,
    db: std::path::PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let paths = ConfigPaths {
        config_dir: base.join("config"),
        data_dir: base.join("data"),
    };
    let project = base.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&paths.config_dir).unwrap();
    Env {
        db: base.join("agentcode.db"),
        _tmp: tmp,
        paths,
        project,
    }
}

async fn start(e: &Env, config: LoadedConfig) -> Started {
    start_with(e, config, vec![DefaultAgent::new("mock")]).await
}

async fn start_with(e: &Env, config: LoadedConfig, defaults: Vec<DefaultAgent>) -> Started {
    let store = ac_store::Store::open(&e.db).await.unwrap();
    let registry = DriverRegistry::new()
        .with(Arc::new(MockDriver::new()))
        .unwrap();
    let mut setup = ServerSetup::new(config, store, registry, LocalZone::utc());
    setup.telemetry_env = EnvOverride::NONE;
    setup.default_agents = defaults;
    let s = setup.start().await.unwrap();
    s.server.wait_repaired().await;
    s
}

#[tokio::test(start_paused = true)]
async fn only_the_driver_kinds_named_get_a_default_agent() {
    let e = env();
    let s = start_with(&e, quiet(&e), Vec::new()).await;
    let mut c = client(&s).await;
    let agents = c.request("agent/list", json!({})).await.unwrap();
    assert_eq!(agents["agents"], json!([]), "{agents}");
}

fn quiet(e: &Env) -> LoadedConfig {
    let mut c = LoadedConfig::defaults(e.paths.clone());
    // No endpoint: nothing is ever sent.
    c.server.telemetry_endpoint = Some(String::new());
    c
}

async fn client(s: &Started) -> TestClient {
    let mut c = TestClient::new(s.server.connect(PeerInfo::trusted_local()));
    c.initialize(None).await.unwrap();
    c
}

#[tokio::test(start_paused = true)]
async fn a_fresh_install_has_an_agent_per_driver_and_keeps_its_id() {
    let e = env();
    let s = start(&e, quiet(&e)).await;
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    let mut c = client(&s).await;
    let agents = c.request("agent/list", json!({})).await.unwrap();
    let list = agents["agents"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], "mock");
    assert_eq!(list[0]["driver"], "mock");
    let info = c.request("server/info", json!({})).await.unwrap();
    let id = info["server"]["id"].clone();
    assert!(id.as_str().unwrap().starts_with("srv_"));
    assert_eq!(info["data_dir"], json!(e.paths.data_dir));
    // It works end to end: a project, a session, a turn.
    let p = c
        .request("project/add", json!({"root": e.project}))
        .await
        .unwrap();
    let r = c
        .request(
            "session/create",
            json!({"project_id": p["project"]["id"], "agent_id": "mock"}),
        )
        .await
        .unwrap();
    let sid: SessionId = serde_json::from_value(r["session"]["id"].clone()).unwrap();
    subscribe(&mut c, &sid, None).await;
    let events = run_turn(&mut c, &sid, "hi").await;
    assert_eq!(agent_texts(&events), vec!["You said: hi"]);
    s.server.shutdown().await;
    drop(c);
    drop(s);

    // Restarted: the same id.
    let s = start(&e, quiet(&e)).await;
    let mut c = client(&s).await;
    let info = c.request("server/info", json!({})).await.unwrap();
    assert_eq!(info["server"]["id"], id);
}

#[tokio::test(start_paused = true)]
async fn configured_agents_override_built_ins_and_bad_ones_are_reported() {
    let e = env();
    std::fs::write(
        e.paths.config_file(),
        r#"
[server]
name = "studio"
telemetry_endpoint = ""

[agents.mock]
driver = "mock"
name = "Configured mock"

[agents.ghost]
driver = "no-such-driver"
"#,
    )
    .unwrap();
    std::fs::create_dir_all(e.paths.agents_dir()).unwrap();
    std::fs::write(
        e.paths.agents_dir().join("helper.md"),
        "---\ndriver: mock\ndescription: Helps.\n---\nBe helpful.\n",
    )
    .unwrap();
    std::fs::write(e.paths.agents_dir().join("bad.md"), "---\n: : :\n").unwrap();
    let config = load(e.paths.clone(), None).unwrap();
    let s = start(&e, config).await;
    assert_eq!(s.problems.len(), 2, "{:?}", s.problems);
    assert!(s.problems.iter().any(|p| p.contains("bad.md")));
    assert!(s.problems.iter().any(|p| p.contains("ghost")));
    let mut c = client(&s).await;
    let info = c.request("server/info", json!({})).await.unwrap();
    assert_eq!(info["server"]["name"], "studio");
    let agents = c.request("agent/list", json!({})).await.unwrap();
    let names: Vec<(&str, &str)> = agents["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["id"].as_str().unwrap(), a["name"].as_str().unwrap()))
        .collect();
    assert_eq!(
        names,
        vec![("mock", "Configured mock"), ("helper", "helper")]
    );
}

async fn preview(c: &mut TestClient) -> Value {
    c.request("telemetry/preview", json!({})).await.unwrap()["report"].clone()
}

/// The preview once `done` holds, or after about two seconds of real time.
/// Counts are written by a background task on the blocking pool, which a
/// paused clock does not wait for.
async fn preview_when(c: &mut TestClient, done: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..100 {
        let p = preview(c).await;
        if done(&p) {
            return p;
        }
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(20)))
            .await
            .unwrap();
    }
    preview(c).await
}

#[tokio::test(start_paused = true)]
async fn telemetry_methods_off_on_and_preview_with_observer_counts() {
    let e = env();
    let s = start(&e, quiet(&e)).await;
    let mut c = client(&s).await;
    let st = c.request("telemetry/status", json!({})).await.unwrap();
    assert_eq!(st["enabled"], false);
    assert!(st["endpoint"].is_null());
    // Preview works while off, and holds nothing.
    let p = preview(&mut c).await;
    assert_eq!(p["sessions_started"]["other"], 0);
    let log = c.request("telemetry/log", json!({})).await.unwrap();
    assert!(log["items"].as_array().unwrap().is_empty());

    let st = c
        .request("telemetry/set", json!({"enabled": true}))
        .await
        .unwrap();
    assert_eq!(st["enabled"], true);
    // Counted from now on: a client, a session, a turn, a fork.
    let mut d = client(&s).await;
    let pr = d
        .request("project/add", json!({"root": e.project}))
        .await
        .unwrap();
    let r = d
        .request(
            "session/create",
            json!({"project_id": pr["project"]["id"], "agent_id": "mock"}),
        )
        .await
        .unwrap();
    let sid: SessionId = serde_json::from_value(r["session"]["id"].clone()).unwrap();
    subscribe(&mut d, &sid, None).await;
    run_turn(&mut d, &sid, "counted").await;
    run_turn(&mut d, &sid, "script: fail").await;
    d.request("session/fork", json!({"session_id": sid}))
        .await
        .unwrap();
    let p = preview_when(&mut c, |p| p["features"]["forks"] == 1).await;
    let clients: u64 = p["clients"]
        .as_object()
        .unwrap()
        .values()
        .map(|v| v.as_u64().unwrap())
        .sum();
    assert_eq!(clients, 1, "{p}");
    // A driver kind outside the built-in set counts as `other`.
    assert_eq!(p["sessions_started"]["other"], 2, "{p}");
    assert_eq!(p["turns_completed"]["other"], 1, "{p}");
    assert_eq!(p["turns_failed"]["other"], 1, "{p}");
    assert_eq!(p["features"]["forks"], 1, "{p}");
    let text = p.to_string();
    assert!(!text.contains("mock") && !text.contains(sid.as_str()));

    let st = c.request("telemetry/reset_id", json!({})).await.unwrap();
    assert_eq!(st["enabled"], true);
    // Off again: everything is cleared.
    c.request("telemetry/set", json!({"enabled": false}))
        .await
        .unwrap();
    run_turn(&mut d, &sid, "not counted").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let p = preview(&mut c).await;
    assert_eq!(p["turns_completed"]["other"], 0, "{p}");
    assert_eq!(p["sessions_started"]["other"], 0, "{p}");
}

#[tokio::test]
async fn a_server_that_fails_to_start_stops_the_tasks_it_was_given() {
    let store = ac_store::Store::open_in_memory().await.unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    // A task that would run forever, holding `tx`.
    let task = tokio::spawn(async move {
        let _tx = tx;
        std::future::pending::<()>().await;
    });
    let r = ac_server::Server::builder(store, DriverRegistry::new())
        .agent(ac_server::AgentDefinition::new("a", "missing", "A"))
        .task(task)
        .start()
        .await;
    assert!(r.is_err());
    // The task was aborted, so its sender is gone.
    let gone = tokio::time::timeout(Duration::from_secs(5), rx).await;
    assert!(matches!(gone, Ok(Err(_))), "{gone:?}");
}
