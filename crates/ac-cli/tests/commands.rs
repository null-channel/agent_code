//! `run`, the listing commands, usage, telemetry, tokens over WebSocket and
//! doctor, against a real server on the mock driver.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::os::unix::fs::PermissionsExt;

use common::*;
use serde_json::Value;

#[test]
fn run_prints_the_reply_and_exits_by_how_the_turn_ended() {
    let mut env = Env::new();
    env.serve(&[]);

    let out = env.run(["run", "--agent", "mock", "hello", "there"]);
    assert_eq!(ok(&out).trim(), "You said: hello there");

    // A failed turn: status 1 and the reason on stderr.
    let out = env.run(["run", "--agent", "mock", "script: fail"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("the turn failed"), "{}", stderr(&out));

    // --json: one event per line, ending with turn.completed.
    let out = env.run(["--json", "run", "--agent", "mock", "hi"]);
    let lines: Vec<Value> = ok(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(lines.iter().all(|e| e["scope"] == "session"));
    assert_eq!(lines.last().unwrap()["type"], "turn.completed");
}

#[test]
fn run_answers_permission_requests_by_policy_or_stops() {
    let mut env = Env::new();
    env.serve(&[]);

    // No policy: stop with a message naming the flag.
    let out = env.run(["run", "--agent", "mock", "script: permission"]);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("--permission allow"),
        "{}",
        stderr(&out)
    );

    let out = env.run([
        "run",
        "--agent",
        "mock",
        "--permission",
        "allow",
        "script: permission",
    ]);
    assert!(
        ok(&out).contains("Done: removed `build/`."),
        "{}",
        stdout(&out)
    );

    let out = env.run([
        "run",
        "--agent",
        "mock",
        "--permission",
        "deny",
        "script: permission",
    ]);
    assert!(ok(&out).contains("Permission denied"), "{}", stdout(&out));

    // Questions have their own flag.
    let out = env.run(["run", "--agent", "mock", "script: question"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(stderr(&out).contains("--question"), "{}", stderr(&out));
    let out = env.run([
        "run",
        "--agent",
        "mock",
        "--question",
        "first",
        "script: question",
    ]);
    ok(&out);
}

#[test]
fn ctrl_c_interrupts_the_turn_on_the_server() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    let mut env = Env::new();
    env.serve(&[]);
    let mut child = env
        .cmd([
            "run",
            "--agent",
            "mock",
            r#"script-json: {"steps": [{"op": "message", "text": "started"}, {"op": "sleep", "ms": 20000}, {"op": "message", "text": "too late"}]}"#,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "started");
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(child.id() as i32),
        nix::sys::signal::Signal::SIGINT,
    )
    .unwrap();
    let started = std::time::Instant::now();
    let status = child.wait().unwrap();
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut out, &mut rest).unwrap();
    assert_eq!(status.code(), Some(130), "{rest}");
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    assert!(!rest.contains("too late"), "{rest}");

    // The turn ended on the server too: the session is idle again.
    let sessions = ok_json(&env.run(["--json", "sessions"]));
    assert_eq!(sessions[0]["status"], "idle", "{sessions}");
}

#[test]
fn listing_commands_and_usage_after_a_turn() {
    let mut env = Env::new();
    env.serve(&[]);
    ok(&env.run(["run", "--agent", "mock", "count me"]));

    let agents = ok_json(&env.run(["--json", "agents", "--probe"]));
    assert!(agents.as_array().unwrap().iter().any(|a| a["id"] == "mock"));
    assert!(ok(&env.run(["agents", "--probe"])).contains("mock"));

    let projects = ok_json(&env.run(["--json", "projects"]));
    let projects = projects.as_array().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["root"], s(&env.project));
    assert!(ok(&env.run(["projects"])).contains(&s(&env.project)));

    let sessions = ok_json(&env.run(["--json", "sessions"]));
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    assert_eq!(sessions[0]["agent_id"], "mock");
    assert!(ok(&env.run(["sessions"])).contains("mock"));

    let by_agent = ok_json(&env.run(["--json", "usage", "--since", "1d", "--by", "agent"]));
    assert_eq!(by_agent["total"]["turns"], 1, "{by_agent}");
    assert_eq!(by_agent["groups"][0]["key"], "mock");
    let table = ok(&env.run(["usage", "--by", "agent"]));
    assert!(table.contains("Total"), "{table}");

    let csv = ok(&env.run(["usage", "export", "--format", "csv"]));
    assert_eq!(csv.lines().count(), 2, "{csv}");
    let rows: Value =
        serde_json::from_str(&ok(&env.run(["usage", "export", "--format", "json"]))).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
}

#[test]
fn telemetry_status_enable_and_preview() {
    let mut env = Env::new();
    env.serve(&[]);

    let status = ok_json(&env.run(["--json", "telemetry", "status"]));
    assert_eq!(status["enabled"], false);
    assert!(ok(&env.run(["telemetry", "status"])).contains("off by default"));

    // The configured endpoint is empty: nothing is ever sent.
    let on = ok_json(&env.run(["--json", "telemetry", "enable"]));
    assert_eq!(on["enabled"], true, "{on}");
    assert!(on["reason"].as_str().unwrap().contains("no endpoint"));

    let preview = ok_json(&env.run(["telemetry", "preview"]));
    assert_eq!(preview["schema"], 1);
    assert!(preview["install_id"].is_string());

    let log = ok(&env.run(["telemetry", "log"]));
    assert!(log.contains("No reports"), "{log}");

    // setup asks nothing without a terminal once decided.
    let setup = ok(&env.run(["setup"]));
    assert!(setup.contains("already decided"), "{setup}");
}

#[test]
fn setup_without_a_terminal_asks_nothing_and_records_an_explicit_answer() {
    let mut env = Env::new();
    env.serve(&[]);
    let out = ok(&env.run(["setup"]));
    assert!(out.contains("no terminal"), "{out}");
    let status = ok_json(&env.run(["--json", "telemetry", "status"]));
    assert_eq!(status["detail"]["prompted"], false);

    let out = ok_json(&env.run(["--json", "setup", "--telemetry", "no"]));
    assert_eq!(out["enabled"], false);
    let status = ok_json(&env.run(["--json", "telemetry", "status"]));
    assert_eq!(status["detail"]["prompted"], true);
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn a_token_opens_a_websocket_connection() {
    let mut env = Env::new();
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    env.serve(&["--listen", &addr]);

    let token_file = env.root.join("token");
    let created = ok_json(&env.run([
        "--json",
        "token",
        "create",
        "laptop",
        "--scope",
        "read",
        "--save",
        &s(&token_file),
    ]));
    assert!(
        created.get("secret").is_none(),
        "saved, not printed: {created}"
    );
    let secret = std::fs::read_to_string(&token_file).unwrap();
    assert!(secret.starts_with("act_"));

    let url = format!("ws://{addr}");
    let projects = ok_json(&env.run([
        "--json",
        "--url",
        &url,
        "--token-file",
        &s(&token_file),
        "projects",
    ]));
    assert!(projects.is_array());

    // The scope is enforced: read cannot create tokens.
    let out = env.run([
        "--url",
        &url,
        "--token-file",
        &s(&token_file),
        "token",
        "list",
    ]);
    assert!(!out.status.success());

    // No token: refused.
    let out = env.run(["--url", &url, "projects"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("refused"), "{}", stderr(&out));

    // Printed once when not saved; listed without its secret.
    let shown = ok(&env.run(["token", "create", "phone"]));
    assert!(shown.contains("act_"), "{shown}");
    let list = ok(&env.run(["token", "list"]));
    assert!(list.contains("laptop") && list.contains("phone"));
    assert!(!list.contains("act_"), "{list}");

    let code = ok(&env.run(["pair", "--ttl", "60"]));
    assert!(code.starts_with("Pairing code: "), "{code}");
}

#[test]
fn doctor_reports_tools_paths_server_and_agents() {
    let env = Env::new();
    // Told not to start one: a warning, not a failure, and none is started.
    let out = env.run(["--json", "--no-start", "doctor"]);
    let checks = ok_json(&out);
    let server = checks
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["check"] == "server")
        .unwrap();
    assert_eq!(server["status"], "warn");
    assert!(!env.socket().exists());

    // Otherwise it starts one, like the other commands, and checks the
    // agents on it.
    let checks = ok_json(&env.run(["--json", "doctor"]));
    assert!(env.server_pid().is_some(), "doctor started a server");
    let find = |name: &str| {
        checks
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["check"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("no {name} check in {checks}"))
    };
    assert_eq!(find("git")["status"], "ok");
    assert_eq!(find("server")["status"], "ok");
    assert_eq!(find("agent mock")["status"], "ok");
    // The Claude driver's JavaScript is not built here: both the driver
    // check and the agent say so and name the command that builds it.
    let driver = find("claude driver");
    assert_eq!(driver["status"], "warn");
    assert!(
        driver["detail"].as_str().unwrap().contains("`just build`"),
        "{driver}"
    );
    let agent = find("agent claude");
    assert_eq!(agent["status"], "warn");
    let detail = agent["detail"].as_str().unwrap();
    assert!(detail.contains("not built"), "{detail}");
    assert!(detail.contains("`just build`"), "{detail}");
    assert!(!detail.contains("MODULE_NOT_FOUND"), "{detail}");
    // The built-in model picker is present before a provider is added.
    assert!(
        find("agent native")["detail"]
            .as_str()
            .unwrap()
            .contains("Model Servers")
    );
    for kind in ["acp", "ext"] {
        let name = format!("agent {kind}");
        assert!(
            !checks
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["check"] == name),
            "{name} listed in {checks}"
        );
    }
    assert_eq!(find("data dir")["status"], "ok");
    let text = ok(&env.run(["doctor"]));
    assert!(text.contains("CHECK"), "{text}");
}

#[test]
fn agents_waits_for_the_first_probes_of_a_server_it_started() {
    let env = Env::new();
    // An agent whose probe takes a while: it answers nothing for a second.
    let slow = env.bin.join("slow-agent");
    std::fs::write(&slow, "#!/bin/sh\nexec /bin/sleep 1\n").unwrap();
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        env.config.join("agentcode/config.toml"),
        format!(
            "[server]\ntelemetry_endpoint = \"\"\n\n[agents.slow]\ndriver = \"acp\"\ncommand = [\"{}\"]\n",
            s(&slow)
        ),
    )
    .unwrap();
    // No server: `agents` starts one (which probes its agents) and waits
    // for those first probes instead of listing agents unchecked.
    let agents = ok_json(&env.run(["--json", "agents"]));
    let list = agents.as_array().unwrap();
    let ids: Vec<&str> = list.iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        vec!["codex", "claude", "native", "mock", "slow"],
        "{agents}"
    );
    for a in list {
        assert_ne!(a["availability"], "unknown", "{a}");
    }
    let mock = list.iter().find(|a| a["id"] == "mock").unwrap();
    assert_eq!(mock["availability"], "available", "{mock}");
}

#[test]
fn run_continues_past_a_nonblocking_question_without_a_policy() {
    let mut env = Env::new();
    env.serve(&[]);
    let script = r#"script-json: {"steps":[
        {"op":"emit","event":{"type":"request_opened","request":{
            "id":"async","kind":"question","liveness":"live_async",
            "question":{"questions":[{"id":"0","text":"Any preferences?"}]}
        }}},
        {"op":"message","text":"Still working."},
        {"op":"emit","event":{"type":"request_withdrawn","request_id":"async"}}
    ]}"#;
    let out = env.run(["run", "--agent", "mock", script]);
    assert!(ok(&out).contains("Still working."));
}
