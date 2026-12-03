//! `serve` and `connect --stdio` end to end: the bridge's status
//! notifications, starting a server by itself (once, with two bridges at
//! once), surviving a server restart, and the ssh route.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use serde_json::{Value, json};

/// Initialises, adds the project, creates a mock session and subscribes.
fn open_session(b: &mut Bridge, env: &Env) -> String {
    let init = b.call("initialize", init_params());
    assert_eq!(init["protocol"], 1);
    let project = b.call("project/add", json!({"root": s(&env.project)}));
    let pid = project["project"]["id"].as_str().unwrap().to_owned();
    let session = b.call(
        "session/create",
        json!({"project_id": pid, "agent_id": "mock"}),
    );
    let sid = session["session"]["id"].as_str().unwrap().to_owned();
    b.call("session/subscribe", json!({"session_id": sid}));
    sid
}

fn agent_text(b: &Bridge) -> String {
    b.seen
        .iter()
        .filter(|v| v["method"] == "event" && v["params"]["type"] == "item.completed")
        .filter(|v| v["params"]["data"]["item"]["kind"] == "agent_message")
        .map(|v| {
            v["params"]["data"]["item"]["text"]
                .as_str()
                .unwrap_or("")
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn serve_and_bridge_run_a_turn_with_a_permission_request() {
    let mut env = Env::new();
    let server = env.serve(&[]);
    let mut b = env.bridge(&["--no-start"]);
    b.status("connecting");
    b.status("connected");
    let sid = open_session(&mut b, &env);

    b.call(
        "turn/start",
        json!({"session_id": sid, "input": [{"type": "text", "text": "script: permission"}]}),
    );
    let opened = b.event("request.opened");
    let request = &opened["params"]["data"]["request"];
    assert_eq!(request["kind"], "permission");
    let allow = request["permission"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "allow_once")
        .unwrap()["id"]
        .clone();
    b.call(
        "request/respond",
        json!({
            "session_id": sid,
            "request_id": request["id"],
            "resolution": {"type": "option", "option_id": allow},
        }),
    );
    let done = b.event("turn.completed");
    assert_eq!(done["params"]["data"]["turn"]["status"], "completed");
    assert!(
        agent_text(&b).contains("Done: removed"),
        "{}",
        agent_text(&b)
    );

    // SIGTERM stops the server cleanly: exit 0 and the socket is removed.
    let status = env.stop(server);
    assert!(status.success(), "{status:?}");
    assert!(!env.socket().exists());
    b.status("disconnected");
}

#[test]
fn the_bridge_starts_one_server_even_when_two_start_at_once() {
    let mut env = Env::new();
    let mut a = env.bridge(&[]);
    let mut b = env.bridge(&[]);
    a.status("connected");
    b.status("connected");
    let ia = a.call("initialize", init_params());
    let ib = b.call("initialize", init_params());
    assert_eq!(ia["server"]["id"], ib["server"]["id"]);
    let pid = env
        .server_pid()
        .expect("the started server wrote its pid file");

    // The server outlives the bridges: it is detached from them.
    a.close();
    b.close();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok());
    let log = std::fs::read_to_string(env.data.join("agentcode/server.log")).unwrap();
    assert_eq!(
        log.matches("agentcode server ready").count(),
        1,
        "exactly one server became ready:\n{log}"
    );
    stop_pid(pid);
}

#[test]
fn a_server_restart_under_a_connected_bridge() {
    let mut env = Env::new();
    let first = env.serve(&[]);
    let mut b = env.bridge(&["--no-start"]);
    b.status("connected");
    let sid = open_session(&mut b, &env);

    assert!(env.stop(first).success());
    let down = b.status("disconnected");
    assert!(down["params"]["message"].is_string(), "{down}");

    // While disconnected, a request is answered at once with an error.
    let r = b.request("session/list", json!({}));
    assert_eq!(r["error"]["code"], -32000, "{r}");

    // A new server: the bridge reconnects and replays initialize itself.
    let _second = env.serve(&[]);
    b.status("connected");
    // No initialize from the editor: a resubscribe works because the
    // bridge already sent it.
    let sub = b.call("session/subscribe", json!({"session_id": sid}));
    assert!(
        sub["mode"] == "snapshot" || sub["mode"] == "replay",
        "{sub}"
    );
    b.call(
        "turn/start",
        json!({"session_id": sid, "input": [{"type": "text", "text": "after the restart"}]}),
    );
    let done = b.event("turn.completed");
    assert_eq!(done["params"]["data"]["turn"]["status"], "completed");
    assert!(agent_text(&b).contains("You said: after the restart"));
    // The replayed initialize's answer was not passed to the editor.
    let stray = b
        .seen
        .iter()
        .filter(|v| {
            v.get("id")
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("agentcode-bridge/"))
        })
        .count();
    assert_eq!(stray, 0);
}

#[test]
fn the_bridge_and_commands_reach_a_server_over_ssh() {
    let mut env = Env::new();
    env.serve(&[]);
    // The stand-in ssh runs `agentcode connect --stdio` locally.
    let mut b = env.bridge(&["--ssh", "devbox"]);
    let connected = b.status("connected");
    assert_eq!(connected["params"]["server"], "devbox");
    let init = b.call("initialize", init_params());
    assert_eq!(init["protocol"], 1);
    b.call("project/add", json!({"root": s(&env.project)}));

    let out = env.run(["--ssh", "devbox", "--json", "projects"]);
    let projects = ok_json(&out);
    assert_eq!(projects.as_array().unwrap().len(), 1, "{projects}");
}
