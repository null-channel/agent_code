use super::*;
use ac_protocol::Timestamp;
use ac_server::PeerInfo;
use ac_server::config::{ConfigPaths, load};
use ac_server::launch::ServerSetup;
use ac_server::testing::TestClient;
use ac_store::Store;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;

// Stand in for the supervisor and the child. No credential, agent or
// external service is needed. Record argument boundaries and ACP requests.
const FAKE: &str = r#"#!/bin/sh
printf '%s\n' "$_AGENTCODE_SANDBOX_PLAN" > plan
printf '%s\n' "$@" > args
if [ -n "$CARGO_MANIFEST_DIR" ]; then exit 12; fi
while IFS= read -r line; do
  printf '%s\n' "$line" >> requests
  id=$(printf '%s\n' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9][0-9]*\),.*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"fake"}}\n' "$id" ;;
    *) exit 1 ;;
  esac
done
"#;

#[tokio::test]
async fn user_policy_applies_to_scoped_probes_and_opens_regardless_of_trust() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = dir.join("restricted project");
    fs::create_dir_all(root.join(".agentcode")).unwrap();
    let binary = dir.join("fake nono");
    fs::write(&binary, FAKE).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let paths = ConfigPaths {
        config_dir: dir.to_owned(),
        data_dir: dir.join("data"),
    };
    fs::write(
        paths.config_file(),
        r#"
[server]
telemetry_endpoint = ""
[nono.projects.prj_restricted]
profile = 'review'
credentials = ['test-api']
allow_endpoints = ['test-api:GET:/widgets/*']
agents = ['helper', 'local', 'inline']
[agents.helper]
driver = 'acp'
command = ['missing helper', '--allow-net', 'one argument']
[agents.other]
driver = 'acp'
command = ['other']
"#,
    )
    .unwrap();
    fs::write(
        root.join(".agentcode/config.toml"),
        r#"
[nono.projects.prj_restricted]
profile = 'ignored'
credentials = ['ungranted']
[mcp.inline]
type = 'http'
url = 'https://example.invalid'
headers = { Authorization = 'private-value' }
[agents.inline]
driver = 'acp'
command = ['local-tool']
mcp = ['inline']
[agents.local]
driver = 'acp'
command = ['local-tool']
"#,
    )
    .unwrap();
    let config = load(paths).unwrap();
    assert!(!config.other.contains_key("nono"));
    let zone = config.server.usage_time_zone.resolve();
    let store = Store::open_in_memory().await.unwrap();
    for (id, path) in [("prj_restricted", root.as_path()), ("prj_normal", dir)] {
        store
            .insert_project(
                serde_json::from_value(json!({
                    "id": id, "root": path, "name": id, "created_at": Timestamp::now(),
                }))
                .unwrap(),
            )
            .await
            .unwrap();
    }
    let drivers = super::super::registry::assemble_with_executable(
        &config,
        &Catalog::bundled().unwrap(),
        dir,
        false,
        || Ok(binary.clone()),
    )
    .unwrap();
    let mut setup = ServerSetup::new(config, store, drivers.registry, zone);
    setup.default_agents = drivers.default_agents;
    setup.nono_drivers = drivers.nono_drivers;
    setup.project_drivers = Some(drivers.project_drivers);
    let server = setup.start().await.unwrap().server;
    let mut c = TestClient::new(server.connect(PeerInfo::trusted_local()));
    c.initialize(None).await.unwrap();
    let list = c
        .request("agent/list", json!({"project_id":"prj_normal"}))
        .await
        .unwrap();
    assert!(
        list["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "native")
    );
    let list = c
        .request("agent/list", json!({"project_id":"prj_restricted"}))
        .await
        .unwrap();
    assert_eq!(list["agents"].as_array().unwrap().len(), 1);
    assert_eq!(list["agents"][0]["id"], "helper");
    for id in ["native", "other"] {
        assert!(
            c.request(
                "session/create",
                json!({"project_id":"prj_restricted","agent_id":id})
            )
            .await
            .is_err()
        );
    }
    let params = json!({"project_id":"prj_restricted", "agent_id":"helper"});
    let probe = c.request("agent/probe", params.clone()).await.unwrap();
    assert_eq!(probe["agent"]["probe"]["installed"], true, "{probe}");
    let args = fs::read_to_string(root.join("args")).unwrap();
    let plan: Value = serde_json::from_slice(&fs::read(root.join("plan")).unwrap()).unwrap();
    assert_eq!(plan["project_id"], "prj_restricted");
    assert_eq!(plan["policy"]["profile"], "review");
    assert_eq!(plan["policy"]["credentials"], json!(["test-api"]));
    assert_eq!(
        plan["policy"]["allow_endpoints"],
        json!(["test-api:GET:/widgets/*"])
    );
    assert_eq!(
        args.lines().collect::<Vec<_>>(),
        [
            "sandbox-worker",
            "--",
            "missing helper",
            "--allow-net",
            "one argument"
        ]
    );
    c.request("session/create", params.clone()).await.unwrap();
    c.request(
        "project/trust",
        json!({"project_id":"prj_restricted","trusted":true}),
    )
    .await
    .unwrap();
    c.request(
        "session/create",
        json!({"project_id":"prj_restricted","agent_id":"local"}),
    )
    .await
    .unwrap();
    let err = c
        .request(
            "session/create",
            json!({"project_id":"prj_restricted","agent_id":"inline"}),
        )
        .await
        .unwrap_err();
    assert!(err.rpc().unwrap().message.contains("MCP"));
    assert!(!err.rpc().unwrap().message.contains("private-value"));
    let args = fs::read_to_string(root.join("args")).unwrap();
    assert!(args.ends_with("--\nlocal-tool\n"));
    let trusted_plan: Value =
        serde_json::from_slice(&fs::read(root.join("plan")).unwrap()).unwrap();
    assert_eq!(plan, trusted_plan);
    assert!(!trusted_plan.to_string().contains("ungranted"));
    let requests = fs::read_to_string(root.join("requests")).unwrap();
    assert!(!requests.contains("test-api"));
    let mut count = 0;
    for line in requests.lines() {
        let msg: Value = serde_json::from_str(line).unwrap();
        if msg["method"] == "initialize" {
            count += 1;
            let caps = &msg["params"]["clientCapabilities"];
            assert_ne!(caps["terminal"], true);
            assert_ne!(caps["fs"]["readTextFile"], true);
            assert_ne!(caps["fs"]["writeTextFile"], true);
        }
    }
    assert_eq!(count, 3);
    fs::remove_file(binary).unwrap();
    let error = c.request("session/create", params).await.unwrap_err();
    assert!(
        error.rpc().unwrap().message.contains("fake nono"),
        "{error:?}"
    );
    server.shutdown().await;
}

#[test]
fn project_environment_cannot_control_the_supervisor() {
    let supervisor = Supervisor {
        project_id: ProjectId::generate(),
        binary: "/usr/bin/agentcode".into(),
        access: None,
        policy: toml::from_str("profile='review'").unwrap(),
    };
    let env = BTreeMap::from([("PATH".to_string(), "private-value".to_string())]);
    let error = supervisor
        .command(Some("/tmp"), "tool", &[], &env)
        .unwrap_err();
    assert!(!error.to_string().contains("private-value"));
    assert!(
        supervisor
            .command(None, "tool", &[], &BTreeMap::new())
            .is_err()
    );
}

#[tokio::test]
async fn all_process_drivers_use_the_workspace_and_the_selected_profile() {
    use ac_protocol::driver::DriverProbeParams;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("worktree");
    fs::create_dir(&root).unwrap();
    let binary = tmp.path().join("nono");
    fs::write(
        &binary,
        r#"#!/bin/sh
printf '%s\n' "$_AGENTCODE_SANDBOX_PLAN" > plan
printf '%s\n' "$@" > args
exit 1
"#,
    )
    .unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let config = Nono {
        projects: BTreeMap::from([(
            ProjectId::generate(),
            toml::from_str("profile='my-pack/review'").unwrap(),
        )]),
    };
    let mut hosts = Vec::new();
    let registries = registries(
        &config,
        &Catalog::bundled().unwrap(),
        &crate::claude::locate(&toml::Table::new()),
        &mut hosts,
        &super::super::project_native::NativeForProjects::new(
            BTreeMap::new(),
            Catalog::bundled().unwrap(),
            tmp.path().join("state"),
            Vec::new(),
        ),
        &binary,
    )
    .unwrap();
    let registry = registries.values().next().unwrap();
    assert_eq!(registry.kinds().count(), 5);
    for kind in registry.kinds() {
        let driver = registry.get(kind.as_str()).unwrap();
        let mut settings = serde_json::Map::new();
        if kind.as_str() != ac_agent::NATIVE_KIND {
            settings.insert(
                "command".into(),
                json!(["nonexistent-test-program", "two words"]),
            );
        }
        driver
            .probe(&DriverProbeParams {
                agent_id: "example".into(),
                agent_settings: settings,
                cwd: Some(root.to_string_lossy().into_owned()),
            })
            .await;
        let args = fs::read_to_string(root.join("args")).unwrap();
        fs::remove_file(root.join("args")).unwrap();
        let plan: Value = serde_json::from_slice(&fs::read(root.join("plan")).unwrap()).unwrap();
        assert_eq!(plan["policy"]["profile"], "my-pack/review");
        if kind.as_str() == ac_agent::NATIVE_KIND {
            assert!(plan["state"].is_string());
            assert!(args.ends_with("native-worker\n"));
            continue;
        }
        assert!(plan["state"].is_null());
        assert!(
            args.starts_with("sandbox-worker\n--\nnonexistent-test-program\ntwo words\n"),
            "{kind}: {args}"
        );
    }
}

// Exercise the actual CLI as a worker. The fake supervisor substitutes a
// loopback mock for nono's HTTP proxy and captures the private stdio traffic.
#[tokio::test]
async fn nullius_uses_only_temporary_auth_and_project_state() {
    use axum::{
        Json, Router,
        http::HeaderMap,
        routing::{get, post},
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    fs::create_dir_all(root.join(".agentcode/agents")).unwrap();
    fs::write(
        root.join(".agentcode/agents/scout.md"),
        "---\ndriver: native\nmode: subagent\ndescription: Scout\n---\nprivate scout prompt",
    )
    .unwrap();
    fs::write(
        root.join(".agentcode/agents/reviewer.md"),
        "---\ndriver: native\nmode: subagent\ndescription: Reviewer\n---\nallowed reviewer prompt",
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let chat = post(
        move |headers: HeaderMap, Json(body): Json<Value>| async move {
            tx.send((headers, body)).unwrap();
            let reply =
                json!({"choices":[{"index":0,"delta":{"content":"done"},"finish_reason":"stop"}]});
            (
                [("content-type", "text/event-stream")],
                format!("data: {reply}\n\ndata: [DONE]\n\n"),
            )
        },
    );
    let app = Router::new()
        .route(
            "/desk/v1/models",
            get(|| async { Json(json!({"data":[{"id":"mock"}]})) }),
        )
        .route("/desk/v1/chat/completions", chat);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let binary = tmp.path().join("fake-nono");
    fs::write(
        &binary,
        format!(
            r#"#!/bin/sh
set -eu
while [ "$1" != "--" ]; do shift; done
shift
test "$2" = native-worker
echo $$ >> launches
export NONO_PROXY_TOKEN=session-only
export DESK_BASE_URL=http://{addr}/desk
while IFS= read -r line; do
    printf '%s\n' "$line" >> wire
    printf '%s\n' "$line"
    case "$line" in *'"method":"driver/shutdown"'*) break ;; esac
done | "$@"
"#
        ),
    )
    .unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let paths = ConfigPaths {
        config_dir: tmp.path().into(),
        data_dir: tmp.path().join("data"),
    };
    fs::write(
        paths.config_file(),
        r#"
[server]
telemetry_endpoint = ""
[nono.projects.prj_review]
profile='review'
credentials=['desk']
agents=['native','reviewer']
[providers.desk]
kind='openai_compatible'
base_url='http://127.0.0.1:9/private-origin'
headers={"X-Private"="private-header"}
api_key={file='/private-key'}
"#,
    )
    .unwrap();
    let config = load(paths).unwrap();
    let zone = config.server.usage_time_zone.resolve();
    let store = Store::open_in_memory().await.unwrap();
    let project = json!({
        "id":"prj_review","root":root,"name":"Review","created_at":Timestamp::now()
    });
    store
        .insert_project(serde_json::from_value(project).unwrap())
        .await
        .unwrap();
    let state = tmp.path().join("state");
    let d = super::super::registry::assemble_with_executable(
        &config,
        &Catalog::bundled().unwrap(),
        &state,
        false,
        || Ok(binary.clone()),
    )
    .unwrap();
    let mut setup = ServerSetup::new(config, store, d.registry, zone);
    setup.default_agents = d.default_agents;
    setup.nono_drivers = d.nono_drivers;
    setup.local_models = Some(d.project_drivers.clone());
    setup.project_drivers = Some(d.project_drivers);
    setup.rule_enforcing = d.rule_enforcing;
    let server = setup.start().await.unwrap().server;
    let mut c = TestClient::new(server.connect(PeerInfo::trusted_local()));
    c.initialize(None).await.unwrap();
    let params = json!({"project_id":"prj_review","agent_id":"native"});
    let result = c.request("agent/probe", params.clone()).await.unwrap();
    assert_eq!(result["agent"]["models"][0]["id"], "desk/mock", "{result}");
    c.request(
        "project/trust",
        json!({"project_id":"prj_review","trusted":true}),
    )
    .await
    .unwrap();
    let mut create = params.clone();
    create["config"] = json!({"model":"desk/mock"});
    let opened = c.request("session/create", create.clone()).await.unwrap();
    super::super::local_models_tests::complete_turn(&mut c, &opened["session"]["id"]).await;
    let (headers, body) = rx.try_recv().unwrap();
    assert_eq!(headers["authorization"], "Bearer session-only");
    assert!(!headers.contains_key("x-private"));
    assert_eq!(body["model"], "mock");
    c.request("session/create", create.clone()).await.unwrap();
    assert_eq!(
        fs::read_to_string(root.join("launches"))
            .unwrap()
            .lines()
            .count(),
        3
    );
    assert!(state.join("sandbox/prj_review/sessions").exists());
    assert!(!state.join("sessions").exists());
    let wire = fs::read_to_string(root.join("wire")).unwrap();
    assert!(wire.contains("allowed reviewer prompt"));
    assert!(
        !wire
            .lines()
            .next()
            .unwrap()
            .contains("allowed reviewer prompt")
    );
    for forbidden in [
        "private-header",
        "private-key",
        "private-origin",
        "session-only",
        "private scout prompt",
    ] {
        assert!(
            !wire.contains(forbidden),
            "{forbidden} escaped into the worker bootstrap"
        );
    }
    fs::remove_file(binary).unwrap();
    assert!(c.request("session/create", create).await.is_err());
    server.shutdown().await;
}
