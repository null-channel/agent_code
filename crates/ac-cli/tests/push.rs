//! `push` and `pr` against a real server on the mock driver: a project
//! whose `origin` reads as a GitHub repository while git reaches a local
//! bare one (`url.<bare>.insteadOf`), and a stand-in `gh`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::two::Two;
use common::*;
use serde_json::{Value, json};

const GITHUB: &str = "https://github.com/me/app.git";
const PULL: &str = "https://github.com/me/app/pull/1";

/// The near installation with a `gh` that finds or opens one pull request,
/// and its project published, its `origin` on "GitHub".
fn setup() -> Two {
    let two = Two::configured(|near| {
        let log = near.root.join("gh.log");
        let open = near.root.join("pr-open");
        let gh = near.script(
            "gh",
            &format!(
                "echo \"$@\" >> '{log}'\n\
                 case \"$1 $2\" in\n\
                 'pr list') if [ -f '{open}' ]; then echo '[{{\"url\":\"{PULL}\"}}]'; else echo '[]'; fi ;;\n\
                 'pr create') : > '{open}'; echo 'Creating pull request'; echo '{PULL}' ;;\n\
                 *) exit 1 ;;\n\
                 esac",
                log = s(&log),
                open = s(&open),
            ),
        );
        format!("\n[projects]\ngh = \"{}\"\n", s(&gh))
    });
    two.publish_near_project();
    let p = &two.near.project;
    two.near.git(p, &["remote", "set-url", "origin", GITHUB]);
    let key = format!("url.{}.insteadOf", s(&two.hub));
    two.near.git(p, &["config", &key, GITHUB]);
    two
}

fn only_session(env: &Env) -> String {
    let all = ok_json(&env.run(["--json", "sessions"]));
    assert_eq!(all.as_array().unwrap().len(), 1, "{all:#}");
    all[0]["id"].as_str().unwrap().to_owned()
}

#[test]
fn push_commits_and_pushes_or_says_there_is_nothing_to_push() {
    let two = setup();
    let env = &two.near;
    ok(&env.run(["run", "--agent", "mock", "hi"]));
    let sid = only_session(env);
    let before = two.hub_head("main").unwrap();

    // Changes: committed with the session's title, then pushed.
    std::fs::write(env.project.join("a.txt"), "a\n").unwrap();
    let out = ok(&env.run(["push", &sid]));
    let head = two.hub_head("main").unwrap();
    assert_ne!(head, before);
    assert_eq!(
        out.trim(),
        format!("Committed {} and pushed main.", &head[..12])
    );

    // Nothing to push.
    let out = ok(&env.run(["push", &sid]));
    assert!(out.starts_with("Nothing to push: main"), "{out}");
    assert_eq!(two.hub_head("main").unwrap(), head);

    // With a message, as JSON.
    std::fs::write(env.project.join("b.txt"), "b\n").unwrap();
    let r = ok_json(&env.run(["--json", "push", &sid, "--message", "Add b"]));
    assert_eq!(r["branch"], "main");
    assert_eq!(r["pushed"], true);
    let head = two.hub_head("main").unwrap();
    assert_eq!(r["commit"], head);
    let subject = env.git(&two.hub, &["log", "-1", "--format=%s", "main"]);
    assert_eq!(subject, "Add b");

    // Not a session id; an unknown session: the server's words.
    let out = env.run(["push", "nonsense"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("is not a session id"),
        "{}",
        stderr(&out)
    );
    let out = env.run(["push", "ses_0123456789abcdef0123456789abcdef"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).starts_with("agentcode: "), "{}", stderr(&out));
}

#[test]
fn pr_pushes_then_opens_a_pull_request_or_finds_the_open_one() {
    let mut two = setup();
    // On the default branch: refused with the server's reason.
    ok(&two.near.run(["run", "--agent", "mock", "hi"]));
    let main_session = only_session(&two.near);
    let out = two.near.run(["pr", &main_session]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("the repository's default branch"),
        "{}",
        stderr(&out)
    );
    assert!(!two.near.root.join("pr-open").exists());

    // In a worktree on its own branch.
    let mut b = two.near.bridge(&["--no-start"]);
    b.call("initialize", init_params());
    let project = b.call("project/add", json!({"root": s(&two.near.project)}));
    let session = b.call(
        "session/create",
        json!({
            "project_id": project["project"]["id"],
            "agent_id": "mock",
            "title": "Feature",
            "workspace": {"mode": "worktree", "branch": "feature"},
        }),
    )["session"]
        .clone();
    b.close();
    let sid = session["id"].as_str().unwrap();
    let path = session["workspace"]["path"].as_str().unwrap();
    std::fs::write(std::path::Path::new(path).join("f.txt"), "f\n").unwrap();

    let out = two
        .near
        .run(["pr", sid, "--title", "Add f", "--body", "Why", "--draft"]);
    assert_eq!(ok(&out).trim(), format!("Opened a pull request: {PULL}"));
    assert!(two.hub_head("feature").is_some());
    let log = std::fs::read_to_string(two.near.root.join("gh.log")).unwrap();
    let create = log.lines().find(|l| l.starts_with("pr create")).unwrap();
    assert!(create.contains("--title Add f --body Why --draft"), "{log}");
    assert!(create.contains("--head feature"), "{log}");

    // Again: the one already open.
    let out = ok(&two.near.run(["pr", sid]));
    assert_eq!(
        out.trim(),
        format!("A pull request is already open: {PULL}")
    );
    let r: Value = ok_json(&two.near.run(["--json", "pr", sid]));
    assert_eq!(r, json!({"url": PULL, "created": false}));
}
