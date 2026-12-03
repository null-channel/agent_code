//! A check starts the program a session would, where a session would. An
//! agent of the user's own configuration with a relative command line is
//! not started without a directory (`agents`, `doctor` outside a project
//! say why); given a project (`agents --project`, `doctor` in a project),
//! it is started in the project's root, as a session there starts it, and
//! never in the directory the server was started in.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::*;
use serde_json::Value;

/// A stand-in agent program in `dir` that notes where it was started.
fn fake_agent(dir: &Path, label: &str, marker: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join("fake-agent.sh");
    std::fs::write(
        &p,
        format!("#!/bin/sh\necho {label} >> '{}'\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// An installation with a user agent `rel` running `./fake-agent.sh`, one
/// such program in the project and another where the server starts.
fn setup() -> (Env, PathBuf) {
    let mut env = Env::new();
    let marker = env.root.join("started");
    let elsewhere = env.root.join("elsewhere");
    fake_agent(&env.project, "project", &marker);
    fake_agent(&elsewhere, "elsewhere", &marker);
    std::fs::write(
        env.config.join("agentcode/config.toml"),
        "[server]\ntelemetry_endpoint = \"\"\n\n[agents.rel]\ndriver = \"acp\"\n\
         command = [\"./fake-agent.sh\"]\n",
    )
    .unwrap();
    env.serve_from(&elsewhere, &[]);
    (env, marker)
}

fn started(marker: &Path) -> String {
    std::fs::read_to_string(marker).unwrap_or_default()
}

fn rel_of(list: &Value) -> Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "rel")
        .unwrap()
        .clone()
}

#[test]
fn without_a_project_a_relative_command_is_not_started_and_says_why() {
    let (env, marker) = setup();
    let rel = rel_of(&ok_json(&env.run(["--json", "agents", "--probe"])));
    assert_eq!(rel["availability"], "unknown", "{rel}");
    let m = rel["probe"]["message"].as_str().unwrap();
    assert!(m.contains("relative"), "{m}");
    assert!(m.contains("absolute path"), "{m}");
    assert_eq!(started(&marker), "", "a program was started");

    let table = ok(&env.run(["agents"]));
    assert!(table.contains("not checked"), "{table}");
    assert!(table.contains("each session's own directory"), "{table}");
    assert!(table.contains("absolute path"), "{table}");

    // The doctor, in a directory no project holds yet, shows it too.
    let out = env.run(["--json", "doctor"]);
    let checks: Value = serde_json::from_str(&stdout(&out)).unwrap();
    let rel = checks
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["check"] == "agent rel")
        .unwrap();
    let detail = rel["detail"].as_str().unwrap();
    assert!(detail.contains("not checked"), "{detail}");
    assert!(detail.contains("relative"), "{detail}");
    assert_eq!(started(&marker), "", "a program was started");
}

#[test]
fn with_a_project_it_is_started_in_the_projects_root() {
    let (env, marker) = setup();
    // `agents --project` on a project that is not trusted.
    ok(&env.run(["projects", "trust", "--yes"]));
    ok(&env.run(["projects", "untrust"]));
    let rel = rel_of(&ok_json(&env.run([
        "--json",
        "agents",
        "--probe",
        "--project",
        ".",
    ])));
    assert_ne!(rel["availability"], "unknown", "{rel}");
    assert_eq!(started(&marker), "project\n");
}

#[test]
fn the_doctor_in_a_trusted_project_starts_it_in_the_projects_root() {
    let (env, marker) = setup();
    ok(&env.run(["projects", "trust", "--yes"]));
    let out = env.run(["--json", "doctor"]);
    let checks: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert!(
        checks
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["check"] == "agent rel"),
        "{checks}"
    );
    assert_eq!(started(&marker), "project\n");
}
