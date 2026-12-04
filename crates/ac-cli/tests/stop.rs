//! `agentcode stop`: stopping the local server, only an older one
//! (`--if-older`), and only one with nothing going on (`--if-idle`). The
//! build time each program reports is set with `AGENTCODE_TEST_BUILT_AT`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use serde_json::{Value, json};

/// The variable that sets the build time a program reports.
const BUILT_AT: &str = "AGENTCODE_TEST_BUILT_AT";

fn stop_json(env: &Env, flags: &[&str], built_at: Option<&str>) -> Value {
    let mut args = vec!["stop", "--json"];
    args.extend_from_slice(flags);
    let mut cmd = env.cmd(&args);
    if let Some(v) = built_at {
        cmd.env(BUILT_AT, v);
    }
    ok_json(&cmd.output().unwrap())
}

#[test]
fn says_so_when_no_server_is_running_and_starts_none() {
    let env = Env::new();
    let out = ok(&env.run(["stop"]));
    assert!(out.contains("No server is running at"), "{out}");
    let v = stop_json(&env, &["--if-older", "--if-idle"], None);
    assert_eq!(v["state"], "not_running");
    assert_eq!(v["stopped"], false);
    assert!(!env.accepting(), "stop started a server");
}

#[test]
fn stops_the_server_in_order_and_another_can_start() {
    let mut env = Env::new();
    let server = env.serve(&[]);
    let pid = env.child_pid(server);
    let v = stop_json(&env, &[], None);
    assert_eq!(v["state"], "stopped");
    assert_eq!(v["stopped"], true);
    assert_eq!(
        v["pid"], pid,
        "the process listening on the socket is the one stopped"
    );
    assert!(
        !env.accepting(),
        "the socket still accepts after stop returned"
    );
    assert!(
        env.exited(server).success(),
        "the server did not stop cleanly"
    );
    assert_eq!(env.server_pid(), None, "the server left its pid file");
    // Nothing is left in the way of the next server.
    env.serve(&[]);
    let out = ok(&env.run(["sessions", "--no-start"]));
    assert!(out.contains("No sessions"), "{out}");
}

#[test]
fn if_older_leaves_a_server_of_the_same_build_or_a_newer_one() {
    let mut env = Env::new();
    env.serve(&[]);
    let v = stop_json(&env, &["--if-older"], None);
    assert_eq!(v["state"], "current");
    assert_eq!(v["stopped"], false);
    assert_eq!(v["older"], false);
    assert_eq!(v["server_built_at"], v["built_at"]);
    // A program built before the server never replaces it.
    let v = stop_json(&env, &["--if-older"], Some("1000"));
    assert_eq!(v["state"], "current");
    assert!(env.accepting());
    let out = ok(&env.run(["stop", "--if-older"]));
    assert!(out.contains("not older than this program"), "{out}");
}

#[test]
fn if_older_stops_a_server_built_earlier() {
    let mut env = Env::new();
    let server = env.serve_env(&[], &[(BUILT_AT, "1000")]);
    let v = stop_json(&env, &["--if-older", "--if-idle"], None);
    assert_eq!(v["state"], "stopped");
    assert_eq!(v["older"], true);
    assert_eq!(v["server_built_at"], "1970-01-01T00:16:40.000Z");
    assert!(env.exited(server).success());
    assert!(!env.accepting());
}

#[test]
fn if_older_stops_a_server_that_does_not_say_when_it_was_built() {
    // As a server from before servers said does.
    let mut env = Env::new();
    let server = env.serve_env(&[], &[(BUILT_AT, "unknown")]);
    let v = stop_json(&env, &["--if-older"], None);
    assert_eq!(v["state"], "stopped");
    assert_eq!(v["older"], true);
    assert_eq!(v.get("server_built_at"), None);
    assert!(env.exited(server).success());
}

#[test]
fn if_older_stops_nothing_when_this_program_does_not_know_its_own_build_time() {
    let mut env = Env::new();
    env.serve_env(&[], &[(BUILT_AT, "1000")]);
    let v = stop_json(&env, &["--if-older"], Some("unknown"));
    assert_eq!(v["state"], "unknown");
    assert_eq!(v["stopped"], false);
    assert!(env.accepting());
}

#[test]
fn if_idle_leaves_a_server_with_a_request_waiting_and_plain_stop_ends_it() {
    let mut env = Env::new();
    let server = env.serve_env(&[], &[(BUILT_AT, "1000")]);
    let mut b = env.bridge(&["--no-start"]);
    b.status("connecting");
    b.status("connected");
    b.call("initialize", init_params());
    let project = b.call("project/add", json!({"root": s(&env.project)}));
    let session = b.call(
        "session/create",
        json!({"project_id": project["project"]["id"], "agent_id": "mock"}),
    );
    let sid = session["session"]["id"].as_str().unwrap().to_owned();
    b.call("session/subscribe", json!({"session_id": sid}));
    b.call(
        "turn/start",
        json!({"session_id": sid, "input": [{"type": "text", "text": "script: permission"}]}),
    );
    b.event("request.opened");

    let v = stop_json(&env, &["--if-older", "--if-idle"], None);
    assert_eq!(v["state"], "busy");
    assert_eq!(v["busy"], 1);
    assert_eq!(v["older"], true);
    assert_eq!(v["stopped"], false);
    assert!(env.accepting());
    let out = ok(&env.run(["stop", "--if-idle"]));
    assert!(
        out.contains("1 session has a turn running or a request waiting"),
        "{out}"
    );

    // Without --if-idle it is stopped all the same, in order.
    let v = stop_json(&env, &["--if-older"], None);
    assert_eq!(v["state"], "stopped");
    assert_eq!(v["busy"], 1);
    assert!(env.exited(server).success());
}

#[test]
fn the_doctor_says_when_the_server_is_from_an_older_build() {
    let mut env = Env::new();
    env.serve_env(&[], &[(BUILT_AT, "1000")]);
    let checks = ok_json(&env.run(["--json", "--no-start", "doctor"]));
    let find = |name: &str| {
        checks
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["check"] == name)
            .cloned()
    };
    let server = find("server").unwrap();
    assert!(
        server["detail"]
            .as_str()
            .unwrap()
            .contains("built 1970-01-01T00:16:40.000Z"),
        "{server}"
    );
    let build = find("server build").expect("no warning about the older server");
    assert_eq!(build["status"], "warn");
    assert!(
        build["detail"]
            .as_str()
            .unwrap()
            .contains("agentcode stop --if-older")
    );

    // A server of this very build gets no such warning.
    let v = stop_json(&env, &["--if-older"], None);
    assert_eq!(v["state"], "stopped");
    env.serve(&[]);
    let checks = ok_json(&env.run(["--json", "--no-start", "doctor"]));
    assert!(
        !checks
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["check"] == "server build"),
        "{checks}"
    );
}

#[test]
fn stop_is_for_the_local_server_only() {
    let env = Env::new();
    let out = env.run(["stop", "--url", "ws://127.0.0.1:1"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("local server only"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn the_server_says_when_its_program_was_built() {
    let mut env = Env::new();
    env.serve_env(&[], &[(BUILT_AT, "1700000000")]);
    let mut b = env.bridge(&["--no-start"]);
    b.status("connecting");
    b.status("connected");
    let init = b.call("initialize", init_params());
    assert_eq!(init["server"]["built_at"], "2023-11-14T22:13:20.000Z");
}
