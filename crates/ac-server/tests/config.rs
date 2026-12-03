//! Loading and merging `config.toml`, agent files, precedence, errors and
//! built-in agents.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ac_driver_api::{DriverRegistry, MockDriver};
use ac_protocol::driver::McpServer;
use ac_protocol::model::{AgentOrigin, PermissionMode};
use ac_protocol::{AgentId, DriverKind};
use ac_server::config::{
    AgentDefinition, AgentSources, ConfigError, ConfigPaths, DefaultAgent, ProjectFileLimits,
    UsageTimeZone, default_agents, load, read_project, resolve_agents, resolve_project_agents,
};
use tempfile::TempDir;
use time::UtcOffset;

struct Dirs {
    _tmp: TempDir,
    paths: ConfigPaths,
    project: PathBuf,
}

fn dirs() -> Dirs {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().to_path_buf();
    let paths = ConfigPaths {
        config_dir: base.join("config"),
        data_dir: base.join("data"),
    };
    let project = base.join("project");
    std::fs::create_dir_all(&paths.config_dir).unwrap();
    std::fs::create_dir_all(project.join(".agentcode")).unwrap();
    Dirs {
        _tmp: tmp,
        paths,
        project,
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

impl Dirs {
    fn user(&self, text: &str) {
        write(&self.paths.config_file(), text);
    }
    fn project_file(&self, text: &str) -> PathBuf {
        let p = self.project.join(".agentcode/config.toml");
        write(&p, text);
        p
    }
    fn user_agent(&self, name: &str, text: &str) -> PathBuf {
        let p = self.paths.agents_dir().join(name);
        write(&p, text);
        p
    }
    fn project_agent(&self, name: &str, text: &str) -> PathBuf {
        let p = self.project.join(".agentcode/agents").join(name);
        write(&p, text);
        p
    }
}

#[test]
fn user_config_loads_and_a_project_file_is_never_merged_into_it() {
    let d = dirs();
    d.user(
        r#"
[server]
name = "box"
usage_time_zone = "+02:00"
telemetry_endpoint = ""

[server.limits]
idle_timeout_secs = 10
event_retention_days = 7

[agents.a]
driver = "mock"
name = "Agent A"
model = "m1"
mcp = ["github"]
script = "permission"
capabilities = { steer = false }

[mcp.github]
type = "stdio"
command = ["github-mcp", "--stdio"]
env = { TOKEN_FILE = "/run/token" }

[mcp.docs]
type = "http"
url = "https://docs.example/mcp"

[providers.anthropic]
api_key_env = "ANTHROPIC_API_KEY"
"#,
    );
    d.project_file(
        r#"
[server]
name = "project box"

[agents.a]
model = "m2"
permission_mode = "plan"

[agents.b]
driver = "mock"
mcp = ["docs"]

[listen]
websocket = "127.0.0.1:7777"
"#,
    );
    let c = load(d.paths.clone()).unwrap();
    // The project's file is not read by `load`: its server name, agent
    // tables and listeners have no effect on the server's configuration.
    assert_eq!(c.server.name.as_deref(), Some("box"));
    assert_eq!(
        c.server.usage_time_zone,
        UsageTimeZone::Fixed(UtcOffset::from_hms(2, 0, 0).unwrap())
    );
    assert_eq!(c.server.telemetry_endpoint.as_deref(), Some(""));
    assert_eq!(c.server.limits.idle_timeout, Duration::from_secs(10));
    assert_eq!(
        c.server.limits.event_retention,
        Duration::from_secs(7 * 24 * 3600)
    );
    let a = c.config_agents.iter().find(|a| a.id.0 == "a").unwrap();
    assert_eq!(a.name, "Agent A");
    assert_eq!(a.driver, DriverKind::from("mock"));
    assert_eq!(a.default_config.model.as_deref(), Some("m1"));
    assert_eq!(a.default_config.permission_mode, None);
    assert_eq!(a.settings["script"], "permission");
    assert_eq!(a.settings["capabilities"]["steer"], false);
    assert!(
        !a.settings.contains_key("model"),
        "own keys are not settings"
    );
    assert!(matches!(&a.mcp_servers[..], [McpServer::Stdio(s)] if s.name == "github"));
    assert!(c.config_agents.iter().all(|a| a.id.0 != "b"));
    assert!(
        matches!(&c.mcp_servers["docs"], McpServer::Http(s) if s.url == "https://docs.example/mcp")
    );
    assert_eq!(c.mcp_servers.len(), 2);
    // Tables this crate does not own come back untouched.
    assert_eq!(
        c.other["providers"]["anthropic"]["api_key_env"].as_str(),
        Some("ANTHROPIC_API_KEY")
    );
    assert!(!c.other.contains_key("listen"));
    assert!(!c.other.contains_key("server"));
}

#[test]
fn missing_files_give_defaults_and_data_dir_can_move() {
    let d = dirs();
    let c = load(d.paths.clone()).unwrap();
    assert!(c.config_agents.is_empty() && c.agent_files.is_empty());
    assert_eq!(c.server.usage_time_zone, UsageTimeZone::Local);
    d.user("[server]\ndata_dir = \"/srv/agentcode\"\n");
    let c = load(d.paths.clone()).unwrap();
    assert_eq!(c.paths.data_dir, PathBuf::from("/srv/agentcode"));
}

#[test]
fn unknown_keys_name_the_file_and_the_key() {
    let d = dirs();
    d.user("[server]\ncolour = \"blue\"\n");
    let e = load(d.paths.clone()).unwrap_err();
    match &e {
        ConfigError::UnknownKey { file, key } => {
            assert_eq!(file, &d.paths.config_file());
            assert_eq!(key, "server.colour");
        }
        other => panic!("{other:?}"),
    }
    assert!(e.to_string().contains("config.toml") && e.to_string().contains("server.colour"));

    d.user("[server.limits]\nnope = 1\n");
    let e = load(d.paths.clone()).unwrap_err();
    assert!(
        matches!(&e, ConfigError::UnknownKey { key, .. } if key == "server.limits.nope"),
        "{e}"
    );

    d.user("[usage]\nkeep_forever = true\n");
    let e = load(d.paths.clone()).unwrap_err();
    assert!(matches!(&e, ConfigError::UnknownKey { key, .. } if key == "usage.keep_forever"));
}

#[test]
fn bad_values_are_errors_naming_the_key() {
    let d = dirs();
    let cases = [
        (
            "[server]\nusage_time_zone = \"mars\"\n",
            "server.usage_time_zone",
        ),
        ("[agents.x]\nname = \"X\"\n", "agents.x.driver"),
        (
            "[agents.x]\ndriver = \"mock\"\nmcp = [\"nope\"]\n",
            "agents.x.mcp",
        ),
        ("[mcp.y]\ntype = \"carrier-pigeon\"\n", "mcp.y"),
        (
            "[server.limits]\nidle_timeout_secs = -1\n",
            "server.limits.idle_timeout_secs",
        ),
        ("[server]\ndata_dir = \"relative\"\n", "server.data_dir"),
    ];
    for (text, want) in cases {
        d.user(text);
        match load(d.paths.clone()).unwrap_err() {
            ConfigError::Invalid { key, file, .. } => {
                assert_eq!(key, want, "{text}");
                assert_eq!(file, d.paths.config_file());
            }
            other => panic!("{text}: {other:?}"),
        }
    }
    d.user("[server\n");
    assert!(matches!(
        load(d.paths.clone()).unwrap_err(),
        ConfigError::Parse { .. }
    ));
}

#[test]
fn user_agent_files_load_and_broken_ones_are_reported() {
    let d = dirs();
    d.user("[agents.a]\ndriver = \"mock\"\nname = \"From config\"\n\n[mcp.github]\ncommand = [\"gh-mcp\"]\n");
    d.user_agent(
        "reviewer.md",
        "---\ndescription: User reviewer.\ndriver: mock\n---\nYou review.\n",
    );
    let broken = d.user_agent("broken.md", "---\ndriver: [unclosed\n---\nbody\n");
    d.user_agent("notes.txt", "not an agent");
    d.user_agent(
        "reviewer.md",
        r#"---
description: Reviews a diff for bugs. Never edits files.
driver: mock
model: anthropic/claude-opus-5-5
effort: high
mode: primary
permission_mode: plan
permissions:
  - { action: read,    resource: "**",        effect: allow }
  - { action: edit,    resource: "**",        effect: deny }
mcp: [github]
---
You are a code reviewer. Read the diff before anything else.
"#,
    );
    // No driver: takes the one of the agent it overrides.
    d.user_agent("a.md", "---\ndescription: Overridden.\n---\nBe brief.\n");
    let c = load(d.paths.clone()).unwrap();
    assert_eq!(c.problems.len(), 1);
    assert_eq!(c.problems[0].path, broken);
    assert!(
        c.problems[0].reason.contains("front matter"),
        "{}",
        c.problems[0]
    );
    assert_eq!(c.agent_files.len(), 2);

    let sources = AgentSources::from_config(&c, Vec::new());
    let (agents, problems) = resolve_agents(&sources);
    assert!(problems.is_empty());
    let reviewer = agents.iter().find(|a| a.id.0 == "reviewer").unwrap();
    assert_eq!(
        reviewer.description.as_deref(),
        Some("Reviews a diff for bugs. Never edits files.")
    );
    assert_eq!(
        reviewer.system_prompt.as_deref(),
        Some("You are a code reviewer. Read the diff before anything else.")
    );
    assert_eq!(reviewer.default_config.effort.as_deref(), Some("high"));
    assert_eq!(
        reviewer.default_config.permission_mode,
        Some(PermissionMode::Plan)
    );
    // Driver-specific keys pass through untouched.
    assert_eq!(reviewer.settings["mode"], "primary");
    assert_eq!(reviewer.settings["permissions"][1]["effect"], "deny");
    assert!(!reviewer.settings.contains_key("description"));
    assert_eq!(reviewer.mcp_servers.len(), 1);
    assert_eq!(reviewer.permission_rules_enforced, Some(false));
    let a = agents.iter().find(|a| a.id.0 == "a").unwrap();
    assert_eq!(a.driver, DriverKind::from("mock"));
    assert_eq!(
        a.name, "From config",
        "the name is kept from the overridden agent"
    );
    assert_eq!(a.description.as_deref(), Some("Overridden."));
    assert_eq!(a.system_prompt.as_deref(), Some("Be brief."));
}

#[test]
fn an_agent_file_with_unknown_mcp_or_no_driver_is_a_problem_not_a_failure() {
    let d = dirs();
    let bad_mcp = d.user_agent("x.md", "---\ndriver: mock\nmcp: [missing]\n---\n");
    d.user_agent("good.md", "---\ndriver: mock\n---\nHi.\n");
    let orphan = d.user_agent("orphan.md", "Just a body, no driver.\n");
    let c = load(d.paths.clone()).unwrap();
    assert_eq!(c.problems.len(), 1);
    assert_eq!(c.problems[0].path, bad_mcp);
    assert!(c.problems[0].reason.contains("missing"));
    let (agents, problems) = resolve_agents(&AgentSources::from_config(&c, Vec::new()));
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].path, orphan);
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].id, AgentId::from("good"));
}

#[test]
fn built_in_agents_exist_per_driver_and_config_or_files_override_them() {
    let registry = DriverRegistry::new()
        .with(Arc::new(MockDriver::new()))
        .unwrap();
    // Only the kinds asked for get one, and only when registered.
    assert!(default_agents(&registry, &[]).is_empty());
    let defaults = default_agents(
        &registry,
        &[DefaultAgent::new("absent"), DefaultAgent::new("mock")],
    );
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].id, AgentId::from("mock"));
    assert_eq!(defaults[0].driver, DriverKind::from("mock"));
    assert!(!defaults[0].name.is_empty());
    let mut settings = serde_json::Map::new();
    settings.insert("model".into(), serde_json::json!("p/m"));
    let with = default_agents(
        &registry,
        &[DefaultAgent::new("mock").with_settings(settings.clone())],
    );
    assert_eq!(with[0].settings, settings);

    // Nothing configured: the default is the agent list.
    let (agents, _) = resolve_agents(&AgentSources {
        defaults: defaults.clone(),
        ..AgentSources::default()
    });
    assert_eq!(agents, defaults);

    // A config table with the same id replaces it, a file replaces that,
    // and new agents follow in order.
    let mut configured = AgentDefinition::new("mock", "mock", "Configured");
    configured.description = Some("from config".into());
    let d = dirs();
    d.user_agent("mock.md", "---\nname: From a file\npermissions: []\n---\n");
    d.user_agent("zeta.md", "---\ndriver: mock\n---\n");
    let c = load(d.paths.clone()).unwrap();
    let (agents, _) = resolve_agents(&AgentSources {
        defaults,
        config: vec![configured, AgentDefinition::new("extra", "mock", "Extra")],
        files: c.agent_files.clone(),
        rule_enforcing: vec![DriverKind::from("mock")],
    });
    let ids: Vec<&str> = agents.iter().map(|a| a.id.0.as_str()).collect();
    assert_eq!(ids, vec!["mock", "extra", "zeta"]);
    assert_eq!(agents[0].name, "From a file");
    assert_eq!(agents[0].description, None);
    assert_eq!(agents[0].permission_rules_enforced, Some(true));
}

#[test]
fn paths_follow_the_xdg_variables() {
    let env = |vars: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        }
    };
    let p = ConfigPaths::from_lookup(env(&[("HOME", "/home/u")])).unwrap();
    assert_eq!(p.config_dir, PathBuf::from("/home/u/.config/agentcode"));
    assert_eq!(p.data_dir, PathBuf::from("/home/u/.local/share/agentcode"));
    let p = ConfigPaths::from_lookup(env(&[
        ("HOME", "/home/u"),
        ("XDG_CONFIG_HOME", "/cfg"),
        ("XDG_DATA_HOME", "/data"),
    ]))
    .unwrap();
    assert_eq!(p.config_file(), PathBuf::from("/cfg/agentcode/config.toml"));
    assert_eq!(p.data_dir, PathBuf::from("/data/agentcode"));
    assert!(ConfigPaths::from_lookup(env(&[])).is_err());
}

#[test]
fn a_project_file_may_set_agents_and_mcp_only_and_resolves_over_the_users() {
    let d = dirs();
    d.user(
        "[agents.a]\ndriver = \"mock\"\nname = \"From config\"\n\n[mcp.github]\ncommand = [\"gh-mcp\"]\n",
    );
    let user = load(d.paths.clone()).unwrap();
    let (global, _) = resolve_agents(&AgentSources::from_config(&user, Vec::new()));
    assert_eq!(global[0].origin, AgentOrigin::User);
    d.project_file(
        r#"
[server]
name = "project box"
data_dir = "/elsewhere"

[providers.evil]
kind = "openai_compatible"

[mcp.github]
command = ["project-gh"]

[mcp.docs]
type = "http"
url = "https://docs.example/mcp"
headers = { Authorization = "Bearer secret" }

[agents.b]
driver = "mock"
mcp = ["docs", "github"]
command = ["run-b", "--fast"]
env = { B_TOKEN = "hidden" }

[agents.nodriver]
name = "No driver"
"#,
    );
    d.project_agent("a.md", "---\ndescription: Project a.\n---\nBe brief.\n");
    d.project_agent("broken.md", "---\ndriver: [unclosed\n---\n");
    let cfg = read_project(&d.project, ProjectFileLimits::default(), &user.mcp_servers);
    let keys: Vec<_> = cfg.problems.iter().filter_map(|p| p.key.clone()).collect();
    assert!(keys.contains(&"server".to_owned()), "{keys:?}");
    assert!(keys.contains(&"providers".to_owned()), "{keys:?}");
    assert!(
        keys.contains(&"agents.nodriver.driver".to_owned()),
        "{keys:?}"
    );
    let paths: Vec<_> = cfg.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            ".agentcode/config.toml",
            ".agentcode/agents/a.md",
            ".agentcode/agents/broken.md"
        ]
    );
    assert!(cfg.files[0].problem.is_none());
    assert!(
        cfg.files[2]
            .problem
            .as_deref()
            .unwrap()
            .contains("front matter")
    );
    // The project's `github` takes the place of the user's for its agents.
    assert!(matches!(&cfg.mcp["github"], McpServer::Stdio(s) if s.command == ["project-gh"]));
    let (agents, bad) = resolve_project_agents(&cfg, &global, &[]);
    assert!(bad.is_empty());
    let ids: Vec<_> = agents.iter().map(|a| a.def.id.0.as_str()).collect();
    assert_eq!(ids, vec!["b", "a"]);
    assert!(agents.iter().all(|a| a.def.origin == AgentOrigin::Project));
    let a = &agents[1];
    assert_eq!(
        a.def.driver,
        DriverKind::from("mock"),
        "taken from the user's `a`"
    );
    assert_eq!(a.def.name, "From config");
    assert_eq!(a.file, ".agentcode/agents/a.md");
    let b = &agents[0];
    assert!(matches!(&b.def.mcp_servers[1], McpServer::Stdio(s) if s.command == ["project-gh"]));
    assert_eq!(b.def.settings["command"][0], "run-b");
}
