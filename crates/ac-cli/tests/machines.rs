//! Other computers from the command line: `machines`, `projects create`
//! here and `--on` another computer, the lists' computer column, and
//! `unavailable` once the other computer's server is gone. Two real
//! servers on the mock driver; the near one reaches the far one through a
//! stand-in `ssh`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::two::Two;
use common::*;

#[test]
fn machines_are_added_listed_tried_again_and_removed() {
    let two = Two::new();
    // None yet.
    let out = ok(&two.near.run(["machines"]));
    assert!(out.contains("No other computers"), "{out}");

    let far = two.add_far();
    assert_eq!(far["target"]["ssh"]["host"], "far-host");
    assert!(far["target"]["ssh"].get("command").is_none(), "{far}");

    // The program there can be named; the table shows it with the host.
    let other = ok_json(&two.near.run([
        "--json",
        "machines",
        "add",
        "other-host",
        "--command",
        "/opt/ac/agentcode",
    ]));
    assert_eq!(other["target"]["ssh"]["command"], "/opt/ac/agentcode");
    let table = ok(&two.near.run(["machines"]));
    assert!(table.contains("other-host (/opt/ac/agentcode)"), "{table}");
    ok(&two.near.run(["machines", "remove", "other-host"]));

    // A host that fails: added, and why it is not connected is shown.
    let out = ok(&two.near.run(["machines", "add", "nowhere"]));
    assert!(
        out.contains("nowhere is not connected: ssh: Could not resolve hostname nowhere"),
        "{out}"
    );
    let table = ok(&two.near.run(["machines"]));
    let lines: Vec<&str> = table.lines().collect();
    let words = |l: &str| l.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(
        words(lines[0]),
        ["ID", "NAME", "HOST", "STATUS", "DETAIL"],
        "{table}"
    );
    let far_row = lines.iter().find(|l| l.contains(" far ")).unwrap();
    assert_eq!(
        words(far_row)[1..],
        ["far", "far-host", "connected"],
        "{table}"
    );
    let bad_row = lines.iter().find(|l| l.contains(" nowhere ")).unwrap();
    assert!(bad_row.contains("not connected"), "{table}");
    assert!(bad_row.contains("Could not resolve hostname"), "{table}");

    // Try again now, by name: still failing, and it says so.
    let out = ok(&two.near.run(["machines", "connect", "nowhere"]));
    assert!(out.contains("nowhere is not connected"), "{out}");

    // An unknown name lists the names.
    let out = two.near.run(["machines", "remove", "desk"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("no computer `desk`; the computers are: far, nowhere"),
        "{}",
        stderr(&out)
    );

    // Removed by name, then by id.
    let out = ok(&two.near.run(["machines", "remove", "nowhere"]));
    assert!(out.contains("Removed nowhere."), "{out}");
    let id = far["id"].as_str().unwrap();
    ok(&two.near.run(["machines", "remove", id]));
    let list = ok_json(&two.near.run(["--json", "machines"]));
    assert_eq!(list, serde_json::json!([]));
}

#[test]
fn projects_are_created_from_a_name_or_a_url_here_and_on_another_computer() {
    let two = Two::new();
    two.publish_near_project();
    two.add_far();
    let url = format!("file://{}", s(&two.hub));

    // From a name, here: a git repository in the projects directory.
    let out = two.near.run(["projects", "create", "fresh"]);
    assert!(stderr(&out).contains("making fresh"), "{}", stderr(&out));
    let fresh = two.near.home.join("code/fresh");
    assert!(
        ok(&out).contains(&format!("Created fresh in {}.", s(&fresh))),
        "{}",
        stdout(&out)
    );
    assert!(fresh.join(".git").is_dir());
    // A plain directory in a directory of our choosing.
    let elsewhere = two.near.root.join("elsewhere");
    let out = ok(&two.near.run([
        "projects",
        "create",
        "notes",
        "--none",
        "--dir",
        &s(&elsewhere),
    ]));
    assert!(out.contains("Created notes"), "{out}");
    assert!(elsewhere.join("notes").is_dir() && !elsewhere.join("notes/.git").exists());
    // Two kinds at once, and the flags of a name with a URL, are refused.
    let out = two
        .near
        .run(["projects", "create", "x", "--none", "--local"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let out = two.near.run(["projects", "create", &url, "--none"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("a clone keeps"), "{}", stderr(&out));
    // A failure prints the server's message.
    let out = two.near.run(["projects", "create", "fresh"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("agentcode: "), "{}", stderr(&out));
    // ... with the end of what git said.
    let out = two
        .near
        .run(["projects", "create", "file:///no/such/repo.git"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("does not appear to be a git repository"),
        "{}",
        stderr(&out)
    );

    // From a URL, on the far computer: cloned into its projects directory.
    let out = two.near.run(["projects", "create", &url, "--on", "far"]);
    assert!(stderr(&out).contains("cloning"), "{}", stderr(&out));
    let clone = two.far.home.join("code/hub");
    assert!(
        ok(&out).contains(&format!("Created hub on far in {}.", s(&clone))),
        "{}",
        stdout(&out)
    );
    assert!(clone.join("README.md").is_file());
    // Again: the existing checkout, nothing cloned.
    let out = ok(&two.near.run(["projects", "create", &url, "--on", "far"]));
    assert!(out.contains("hub is already a project on far"), "{out}");

    // The list shows where, with a column only because one is elsewhere.
    let table = ok(&two.near.run(["projects"]));
    let header: Vec<&str> = table.lines().next().unwrap().split_whitespace().collect();
    assert_eq!(header[..3], ["ID", "NAME", "COMPUTER"], "{table}");
    let hub_row = table.lines().find(|l| l.contains(&s(&clone))).unwrap();
    assert!(hub_row.contains(" far "), "{table}");
    let fresh_row = table.lines().find(|l| l.contains(&s(&fresh))).unwrap();
    assert!(fresh_row.contains(" here "), "{table}");
    // Machine-readable: the protocol's `machine_id`.
    let far_id = two.machine("far").unwrap()["id"].clone();
    let projects = ok_json(&two.near.run(["--json", "projects"]));
    let hub = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["root"] == s(&clone))
        .unwrap();
    assert_eq!(hub["machine_id"], far_id);
    // An unknown computer lists the names.
    let out = two.near.run(["projects", "create", "x", "--on", "desk"]);
    assert!(
        stderr(&out).contains("no computer `desk`; the computers are: far"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_github_project_is_made_with_the_gh_program() {
    // The stand-in `gh` makes the "GitHub repository" a bare repository.
    let two = Two::configured(|near| {
        near.git(&near.root, &["init", "-q", "--bare", "hub2.git"]);
        let gh = near.script(
            "gh",
            &format!(
                "echo \"$@\" >> '{}'\ngit remote add origin '{}' && git push -q -u origin HEAD",
                s(&near.root.join("gh.log")),
                s(&near.root.join("hub2.git"))
            ),
        );
        format!("\n[projects]\ngh = \"{}\"\n", s(&gh))
    });
    let hub2 = two.near.root.join("hub2.git");
    let log = two.near.root.join("gh.log");
    let out = two
        .near
        .run(["projects", "create", "hubbed", "--github", "--public"]);
    assert!(
        stderr(&out).contains("with a new GitHub repository"),
        "{}",
        stderr(&out)
    );
    let out = ok(&out);
    assert!(out.contains("Created hubbed"), "{out}");
    assert!(
        out.contains(&format!("Its repository: {}", s(&hub2))),
        "{out}"
    );
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(
        logged.starts_with("repo create hubbed --public"),
        "{logged}"
    );
    // --public needs --github.
    let out = two.near.run(["projects", "create", "x", "--public"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    // The far server has no `gh`: it cannot.
    two.add_far();
    let out = two
        .near
        .run(["projects", "create", "x", "--github", "--on", "far"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("far cannot make a GitHub repository"),
        "{}",
        stderr(&out)
    );
}
