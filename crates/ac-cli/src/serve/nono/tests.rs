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
        format!(
            r#"
[server]
telemetry_endpoint = ""
[nono]
binary = '{}'
[nono.projects.prj_restricted]
profile = 'review'
credentials = ['test-api']
allow_endpoints = ['test-api:GET:/widgets/*']
agents = ['helper', 'local', 'native', 'inline']
[agents.helper]
driver = 'acp'
command = ['missing helper', '--allow-net', 'one argument']
[agents.other]
driver = 'acp'
command = ['other']
"#,
            binary.display()
        ),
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
    let drivers =
        super::super::registry::assemble(&config, &Catalog::bundled().unwrap(), dir, false)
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
    assert_eq!(
        args.lines().collect::<Vec<_>>(),
        [
            "--silent",
            "run",
            "--profile",
            "review",
            "--workdir",
            root.to_str().unwrap(),
            "--allow-cwd",
            "--credential",
            "test-api",
            "--allow-endpoint",
            "test-api:GET:/widgets/*",
            "--",
            "missing helper",
            "--allow-net",
            "one argument",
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
    assert!(args.contains("\nreview\n"));
    assert!(!args.contains("ungranted"));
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
        binary: "/usr/bin/nono".into(),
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
    fs::write(&binary, "#!/bin/sh\nprintf '%s\\n' \"$@\" > args\nexit 1\n").unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let config = Nono {
        binary: Some(binary),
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
    )
    .unwrap();
    let registry = registries.values().next().unwrap();
    assert_eq!(registry.kinds().count(), 4);
    for kind in registry.kinds() {
        let driver = registry.get(kind.as_str()).unwrap();
        let mut settings = serde_json::Map::new();
        settings.insert(
            "command".into(),
            json!(["nonexistent-test-program", "two words"]),
        );
        driver
            .probe(&DriverProbeParams {
                agent_id: "example".into(),
                agent_settings: settings,
                cwd: Some(root.to_string_lossy().into_owned()),
            })
            .await;
        let args = fs::read_to_string(root.join("args")).unwrap();
        fs::remove_file(root.join("args")).unwrap();
        assert!(args.starts_with(&format!(
            "--silent\nrun\n--profile\nmy-pack/review\n--workdir\n{}\n--allow-cwd\n--\nnonexistent-test-program\ntwo words\n",
            root.display()
        )), "{kind}: {args}");
    }
}
