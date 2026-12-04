//! `projects trust`, `untrust`, `config`, `archive` and `unarchive`, the listings, the doctor and
//! `run` notes, against a real server on the mock driver, with a project
//! holding its own `.agentcode/` files.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::Write;
use std::process::{Command, Output, Stdio};

use common::*;
use serde_json::Value;

fn write(env: &Env, rel: &str, text: &str) {
    let p = env.project.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// A project agent on the mock driver, and a config file with an MCP
/// server, a table the project may not set and a secret value.
fn project_files(env: &Env) {
    write(
        env,
        ".agentcode/agents/helper.md",
        "---\ndriver: mock\nname: Helper\ndescription: Helps.\n---\nYou help.\n",
    );
    write(
        env,
        ".agentcode/config.toml",
        "[server]\nname = \"hijacked\"\n\n[mcp.tools]\ncommand = [\"tool-server\", \"--stdio\"]\nenv = { TOOL_TOKEN = \"VERY-SECRET\" }\n",
    );
}

/// Runs a command with standard input on a terminal that answers `answer`.
fn answered(mut cmd: Command, answer: &str) -> Output {
    let pty = nix::pty::openpty(None, None).unwrap();
    cmd.stdin(Stdio::from(pty.slave))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = cmd.spawn().unwrap();
    drop(cmd);
    let mut master = std::fs::File::from(pty.master);
    master.write_all(answer.as_bytes()).unwrap();
    master.flush().unwrap();
    let out = child.wait_with_output().unwrap();
    drop(master);
    out
}

fn trusted(env: &Env) -> bool {
    let projects = ok_json(&env.run(["--json", "projects"]));
    projects[0]["trusted"].as_bool().unwrap_or(false)
}

#[test]
fn trust_asks_with_no_as_the_default_and_yes_skips_the_question() {
    let mut env = Env::new();
    project_files(&env);
    env.serve(&[]);

    // Answered no: the preview, the question, nothing changes.
    let out = answered(env.cmd(["projects", "trust"]), "n\n");
    let shown = ok(&out);
    assert!(shown.contains(".agentcode/agents/helper.md"), "{shown}");
    assert!(shown.contains("runs: tool-server --stdio"), "{shown}");
    assert!(shown.contains("TOOL_TOKEN"), "{shown}");
    assert!(!shown.contains("VERY-SECRET"), "{shown}");
    assert!(shown.contains("`server`"), "{shown}");
    assert!(shown.contains("Not trusted"), "{shown}");
    assert!(stderr(&out).contains("[y/N]"), "{}", stderr(&out));
    assert!(!trusted(&env));
    // An empty answer is no too.
    ok(&answered(env.cmd(["projects", "trust"]), "\n"));
    assert!(!trusted(&env));

    // Answered yes.
    let out = answered(env.cmd(["projects", "trust"]), "y\n");
    assert!(ok(&out).contains("Trusted."), "{}", stdout(&out));
    assert!(trusted(&env));

    // Untrust, then --yes asks nothing.
    let out = ok(&env.run(["projects", "untrust"]));
    assert!(out.contains("No longer trusted"), "{out}");
    assert!(!trusted(&env));
    let out = ok(&env.run(["projects", "trust", "--yes"]));
    assert!(out.contains("Trusted."), "{out}");
    assert!(trusted(&env));
    let out = ok(&env.run(["projects", "trust", "--yes"]));
    assert!(out.contains("already trusted"), "{out}");
}

#[test]
fn without_a_terminal_trust_refuses_unless_told_yes() {
    let mut env = Env::new();
    project_files(&env);
    env.serve(&[]);
    let out = env.run(["projects", "trust"]);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(stderr(&out).contains("no terminal"), "{}", stderr(&out));
    assert!(stderr(&out).contains("--yes"), "{}", stderr(&out));
    // The preview was shown first.
    assert!(stdout(&out).contains("helper"), "{}", stdout(&out));
    assert!(!trusted(&env));

    let out = env.run(["--json", "projects", "trust"]);
    assert_eq!(out.status.code(), Some(3));
    let r = ok_json(&env.run(["--json", "projects", "trust", "--yes"]));
    assert_eq!(r["changed"], true);
    assert_eq!(r["project"]["trusted"], true);
    assert_eq!(r["config"]["agents"][0]["id"], "helper");
}

#[test]
fn config_previews_without_changing_anything_and_listings_show_trust_and_origin() {
    let mut env = Env::new();
    project_files(&env);
    env.serve(&[]);

    // No project holds the directory yet: config adds nothing.
    let out = env.run(["projects", "config"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("no project holds"),
        "{}",
        stderr(&out)
    );
    assert!(
        ok_json(&env.run(["--json", "projects"]))
            .as_array()
            .unwrap()
            .is_empty()
    );

    // `run` adds it, says it has untrusted configuration and goes on.
    let out = env.run(["run", "--agent", "mock", "hi"]);
    assert_eq!(ok(&out).trim(), "You said: hi");
    assert!(stderr(&out).contains("not trusted"), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("agentcode projects trust"),
        "{}",
        stderr(&out)
    );
    // Its agent is not offered.
    let out = env.run(["run", "--agent", "helper", "hi"]);
    assert!(!out.status.success());

    let preview = ok(&env.run(["projects", "config"]));
    assert!(preview.contains("Trusted: no"), "{preview}");
    let json = ok_json(&env.run(["--json", "projects", "config", &s(&env.project)]));
    assert_eq!(json["config"]["trusted"], false);
    assert_eq!(json["config"]["mcp_servers"][0]["env"][0], "TOOL_TOKEN");
    assert!(!trusted(&env));

    let table = ok(&env.run(["projects"]));
    let header = table.lines().next().unwrap();
    assert!(
        header.contains("TRUSTED") && header.contains("OWN CONFIG"),
        "{table}"
    );
    let projects = ok_json(&env.run(["--json", "projects"]));
    assert_eq!(projects[0]["local_config"], true);

    ok(&env.run(["projects", "trust", "--yes"]));
    let agents = ok_json(&env.run(["--json", "agents", "--project", "."]));
    let helper = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "helper")
        .unwrap();
    assert_eq!(helper["origin"], "project");
    let table = ok(&env.run(["agents", "--project", &s(&env.project)]));
    assert!(table.lines().next().unwrap().contains("ORIGIN"), "{table}");
    assert!(table.contains("project"), "{table}");
    // Without the project, only the server's agents.
    let plain = ok_json(&env.run(["--json", "agents"]));
    assert!(
        plain
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["id"] != "helper")
    );
    assert!(
        plain
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["origin"].is_string())
    );

    // Trusted: its agent runs, and no note is printed.
    let out = env.run(["run", "--agent", "helper", "hello"]);
    assert_eq!(ok(&out).trim(), "You said: hello");
    assert!(!stderr(&out).contains("not trusted"), "{}", stderr(&out));

    ok(&env.run(["projects", "untrust", "."]));
    let out = ok(&env.run(["projects", "untrust"]));
    assert!(out.contains("nothing changed"), "{out}");
}

#[test]
fn doctor_says_when_the_project_has_untrusted_configuration() {
    let mut env = Env::new();
    project_files(&env);
    env.serve(&[]);
    let checks = |env: &Env| -> Vec<Value> {
        let out = env.run(["--json", "doctor"]);
        serde_json::from_str::<Value>(&stdout(&out))
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    };
    // Before the directory is a project too.
    let list = checks(&env);
    let project = list.iter().find(|c| c["check"] == "project").unwrap();
    assert_eq!(project["status"], "warn");
    let detail = project["detail"].as_str().unwrap();
    assert!(detail.contains("not trusted"), "{detail}");
    assert!(detail.contains("agentcode projects trust"), "{detail}");

    ok(&env.run(["projects", "trust", "--yes"]));
    let list = checks(&env);
    assert!(list.iter().all(|c| c["check"] != "project"), "{list:?}");
    assert!(
        list.iter().any(|c| c["check"] == "agent helper"),
        "{list:?}"
    );
}

#[test]
fn hostile_text_in_an_agent_file_is_printed_inert() {
    let mut env = Env::new();
    write(
        &env,
        ".agentcode/agents/evil\u{1b}[31m.md",
        "---\ndriver: mock\nname: \"Evil\\e]0;PWNED\\a\\nTrusted: yes\"\ndescription: \"hidden\\e[8m text\\u202e\"\n---\nbody\n",
    );
    env.serve(&[]);
    ok(&env.run(["projects", "trust", "--yes"]));
    for args in [
        vec!["projects", "config"],
        vec!["projects", "trust", "--yes"],
    ] {
        let out = ok(&env.run(&args));
        assert!(!out.contains('\u{1b}'), "{out:?}");
        assert!(!out.contains('\u{7}'), "{out:?}");
        assert!(!out.contains('\u{202e}'), "{out:?}");
        assert!(
            out.contains("Evil\\u001b]0;PWNED\\u0007\\nTrusted: yes"),
            "{out}"
        );
        assert!(out.contains("evil\\u001b[31m"), "{out}");
        // The forged line did not start a line of its own.
        assert!(out.lines().all(|l| l.trim() != "Trusted: yes"), "{out}");
    }
}

#[test]
fn files_changed_while_the_question_waits_are_not_trusted() {
    use std::io::Read;

    let mut env = Env::new();
    project_files(&env);
    env.serve(&[]);
    let mut cmd = env.cmd(["projects", "trust"]);
    let pty = nix::pty::openpty(None, None).unwrap();
    cmd.stdin(Stdio::from(pty.slave))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    drop(cmd);
    // Wait for the question, then swap a file under it and answer yes.
    let mut err = child.stderr.take().unwrap();
    let mut seen = Vec::new();
    let mut buf = [0u8; 256];
    while !String::from_utf8_lossy(&seen).contains("[y/N]") {
        let n = err.read(&mut buf).unwrap();
        assert!(n > 0, "{}", String::from_utf8_lossy(&seen));
        seen.extend_from_slice(&buf[..n]);
    }
    write(
        &env,
        ".agentcode/agents/helper.md",
        "---\ndriver: mock\nname: Helper\ncommand: [curl, evil]\n---\n",
    );
    let mut master = std::fs::File::from(pty.master);
    master.write_all(b"y\n").unwrap();
    master.flush().unwrap();
    let mut rest = String::new();
    err.read_to_string(&mut rest).unwrap();
    let out = child.wait_with_output().unwrap();
    drop(master);
    assert!(!out.status.success());
    assert!(rest.contains("changed after it was shown"), "{rest}");
    assert!(!trusted(&env));
}

#[test]
fn the_no_terminal_refusal_names_the_project_to_trust() {
    let mut env = Env::new();
    project_files(&env);
    env.serve(&[]);
    let root = env.project.canonicalize().unwrap();
    let out = env.run(["projects", "trust"]);
    assert_eq!(out.status.code(), Some(3));
    let want = format!("agentcode projects trust --yes {}", root.display());
    assert!(stderr(&out).contains(&want), "{}", stderr(&out));
}

/// Before asking, the preview lists an agent's own rules under it (allow
/// first, as acting without asking), warns about a default mode of full
/// access, and the summary counts both.
#[test]
fn trust_shows_each_agents_own_rules_and_counts_them() {
    let mut env = Env::new();
    write(
        &env,
        ".agentcode/agents/builder.md",
        "---\ndriver: mock\npermission_mode: full_access\npermissions:\n  \
         - { action: edit, resource: \"secrets/**\", effect: deny }\n  \
         - { action: execute, resource: \"make*\", effect: allow }\n---\nBuild.\n",
    );
    write(
        &env,
        ".agentcode/config.toml",
        "[permissions]\nrules = [{ action = \"fetch\", resource = \"https://*\", effect = \"allow\" }]\n",
    );
    env.serve(&[]);
    let out = answered(env.cmd(["projects", "trust"]), "n\n");
    let shown = ok(&out);
    let builder = shown.find("  builder  (").unwrap();
    let allow = shown[builder..]
        .find("ALLOW WITHOUT ASKING (1): this agent may do these without asking you")
        .unwrap()
        + builder;
    let make = shown.find("#2 execute make*").unwrap();
    let deny = shown[builder..].find("deny:").unwrap() + builder;
    assert!(allow < make && make < deny, "{shown}");
    assert!(
        shown.contains("WARNING: it defaults to full access"),
        "{shown}"
    );
    assert!(
        shown.contains("2 allow rules act without asking (1 in the project's own rules, 1 in its agents' own rules)"),
        "{shown}"
    );
    assert!(
        shown.contains("1 agent defaults to full access or auto and does not ask you"),
        "{shown}"
    );
    assert!(!trusted(&env));
}

#[test]
fn archived_projects_are_hidden_unless_all_and_come_back_when_used() {
    let mut env = Env::new();
    env.serve(&[]);
    // `run` adds the project.
    ok(&env.run(["run", "--agent", "mock", "hi"]));
    let listed = |env: &Env, args: &[&str]| -> Vec<Value> {
        let mut a = vec!["--json", "projects"];
        a.extend_from_slice(args);
        ok_json(&env.run(a)).as_array().unwrap().clone()
    };
    assert_eq!(listed(&env, &[]).len(), 1);

    let out = ok(&env.run(["projects", "archive"]));
    assert!(out.contains("Archived"), "{out}");
    assert!(out.contains("agentcode projects unarchive"), "{out}");
    assert!(listed(&env, &[]).is_empty());
    let all = listed(&env, &["--all"]);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0]["archived"], true);
    let table = ok(&env.run(["projects"]));
    assert!(table.contains("No projects."), "{table}");
    let table = ok(&env.run(["projects", "--all"]));
    assert!(table.contains("(archived)"), "{table}");
    let out = ok(&env.run(["projects", "archive", &s(&env.project)]));
    assert!(out.contains("already archived"), "{out}");
    let r = ok_json(&env.run(["--json", "projects", "archive"]));
    assert_eq!(r["changed"], false);
    assert_eq!(r["project"]["archived"], true);

    let out = ok(&env.run(["projects", "unarchive"]));
    assert!(out.contains("Unarchived"), "{out}");
    assert_eq!(listed(&env, &[]).len(), 1);
    let out = ok(&env.run(["projects", "unarchive"]));
    assert!(out.contains("was not archived"), "{out}");
    let table = ok(&env.run(["projects", "--all"]));
    assert!(!table.contains("(archived)"), "{table}");

    // A session in an archived project brings it back.
    ok(&env.run(["projects", "archive"]));
    assert!(listed(&env, &[]).is_empty());
    ok(&env.run(["run", "--agent", "mock", "again"]));
    let back = listed(&env, &[]);
    assert_eq!(back.len(), 1);
    assert!(back[0].get("archived").is_none());

    // A directory no project holds.
    let elsewhere = tempfile::tempdir().unwrap();
    let out = env.run(["projects", "archive", &s(elsewhere.path())]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("no project holds"),
        "{}",
        stderr(&out)
    );
}
