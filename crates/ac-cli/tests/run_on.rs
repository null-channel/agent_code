//! `run --on COMPUTER`: a session in another computer's checkout of the
//! project's repository, cloned there first when there is none; the
//! sessions list's computer column; `--auto-push`; and `unavailable` once
//! the other computer's server is gone. Two real servers on the mock
//! driver; the near one reaches the far one through a stand-in `ssh`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use common::two::Two;
use common::*;
use serde_json::Value;

/// The id of the project whose root is `root`.
fn project_id(env: &Env, root: &std::path::Path) -> Value {
    let projects = ok_json(&env.run(["--json", "projects"]));
    projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["root"] == s(root))
        .unwrap_or_else(|| panic!("no project at {}: {projects:#}", root.display()))["id"]
        .clone()
}

/// The sessions (from `sessions --json`) of one project.
fn sessions_of(env: &Env, project: &Value) -> Vec<Value> {
    let all = ok_json(&env.run(["--json", "sessions"]));
    all.as_array()
        .unwrap()
        .iter()
        .filter(|s| &s["project_id"] == project)
        .cloned()
        .collect()
}

#[test]
fn a_session_runs_in_the_other_computers_checkout_and_stays_listed_when_it_is_gone() {
    let mut two = Two::new();
    two.publish_near_project();
    two.add_far();
    let clone = two.far.home.join("code/hub");

    // Here first: no computer column while everything is here.
    assert_eq!(
        ok(&two.near.run(["run", "--agent", "mock", "here"])).trim(),
        "You said: here"
    );
    let table = ok(&two.near.run(["sessions"]));
    assert!(!table.contains("COMPUTER"), "{table}");

    // No checkout there yet: cloned first, said on stderr.
    let out = two
        .near
        .run(["run", "--agent", "mock", "--on", "far", "hello"]);
    assert_eq!(ok(&out).trim(), "You said: hello");
    let err = stderr(&out);
    assert!(
        err.contains(&format!(
            "far has no checkout of {} yet; cloning it there",
            s(&two.hub)
        )),
        "{err}"
    );
    assert!(
        err.contains(&format!("cloned into {} on far", s(&clone))),
        "{err}"
    );
    assert!(clone.join("README.md").is_file());

    // With a checkout there: used as it is.
    let out = two
        .near
        .run(["run", "--agent", "mock", "--on", "far", "again"]);
    assert_eq!(ok(&out).trim(), "You said: again");
    assert!(!stderr(&out).contains("cloning"), "{}", stderr(&out));
    let far_project = project_id(&two.near, &clone);
    let far_sessions = sessions_of(&two.near, &far_project);
    assert_eq!(far_sessions.len(), 2, "{far_sessions:#?}");

    // The list says where, with the column because some are elsewhere.
    let table = ok(&two.near.run(["sessions"]));
    let header: Vec<&str> = table.lines().next().unwrap().split_whitespace().collect();
    assert_eq!(header[..3], ["ID", "AGENT", "COMPUTER"], "{table}");
    for s in &far_sessions {
        let id = s["id"].as_str().unwrap();
        let row = table.lines().find(|l| l.starts_with(id)).unwrap();
        assert!(row.contains("mock   far "), "{table}");
    }
    assert_eq!(
        table.lines().filter(|l| l.contains(" here ")).count(),
        1,
        "{table}"
    );

    // --auto-push: what the session leaves uncommitted is pushed after the
    // turn.
    let before = two.hub_head("main").unwrap();
    std::fs::write(clone.join("notes.txt"), "from far\n").unwrap();
    let out = two.near.run([
        "run",
        "--agent",
        "mock",
        "--on",
        "far",
        "--auto-push",
        "write notes",
    ]);
    ok(&out);
    let deadline = Instant::now() + WAIT;
    while two.hub_head("main").unwrap() == before {
        assert!(Instant::now() < deadline, "the automatic push never came");
        std::thread::sleep(Duration::from_millis(100));
    }

    // A project with no remote cannot run elsewhere.
    ok(&two.near.run(["projects", "create", "plain"]));
    let plain = two.near.home.join("code/plain");
    let out = two.near.run([
        "run",
        "--agent",
        "mock",
        "--project",
        &s(&plain),
        "--on",
        "far",
        "hi",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("plain has no remote (`origin`)"),
        "{}",
        stderr(&out)
    );

    // The far server goes away: its sessions stay listed, and what needs it
    // says it is not connected, by name, with status 69.
    two.far.stop(two.far_server);
    let deadline = Instant::now() + WAIT;
    while two.machine("far").unwrap()["status"] == "connected" {
        assert!(Instant::now() < deadline, "far stayed connected");
        std::thread::sleep(Duration::from_millis(100));
    }
    let table = ok(&two.near.run(["sessions"]));
    for s in &far_sessions {
        let id = s["id"].as_str().unwrap();
        assert!(table.lines().any(|l| l.starts_with(id)), "{table}");
    }
    let sid = far_sessions[0]["id"].as_str().unwrap();
    let out = two.near.run(["push", sid]);
    assert_eq!(out.status.code(), Some(69), "{}", stderr(&out));
    assert!(
        stderr(&out).starts_with("agentcode: far is not connected"),
        "{}",
        stderr(&out)
    );
    let out = two
        .near
        .run(["run", "--agent", "mock", "--on", "far", "hi"]);
    assert_eq!(out.status.code(), Some(69), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("far is not connected"),
        "{}",
        stderr(&out)
    );
}
