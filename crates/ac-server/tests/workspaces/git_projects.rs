//! `project/create`, `Project.remote` and `capabilities.projects`, on local
//! bare repositories and a script standing in for `gh`.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;

use crate::git_common::Remote;
use ac_protocol::ErrorCode;
use ac_server::services::git::GitWorkspace;
use ac_server::testing::{TestClient, TestServer};
use ac_workspace::{FsLimits, GitConfig, WorkspaceOptions};
use serde_json::{Value, json};

fn data_of(e: &ac_protocol::events::Event) -> Value {
    serde_json::to_value(e).unwrap()["data"].clone()
}

fn code(e: &ac_server::testing::TestError) -> ErrorCode {
    e.rpc().expect("an rpc error").code
}

/// A second bare repository, not the test project's.
fn other_bare(r: &Remote) -> PathBuf {
    let bare = r.base.join("other.git");
    r.git_in(
        &r.base,
        &[
            "clone",
            "-q",
            "--bare",
            r.repo.root.to_str().unwrap(),
            "other.git",
        ],
    );
    bare
}

async fn listed(c: &mut TestClient) -> Vec<Value> {
    c.request("project/list", json!({})).await.unwrap()["projects"]
        .as_array()
        .unwrap()
        .clone()
}

#[tokio::test(start_paused = true)]
async fn capabilities_say_what_can_be_made() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.raw_client(ac_server::PeerInfo::trusted_local());
    let init = c.initialize(None).await.unwrap();
    assert!(init.capabilities.projects.create);
    assert!(!init.capabilities.projects.github);
    assert!(init.capabilities.workspace.push);
    let gh = r.script("gh", "exit 0");
    let ts = r.server(r.limits(Some(&gh))).start().await.unwrap();
    let mut c = ts.raw_client(ac_server::PeerInfo::trusted_local());
    let init = c.initialize(None).await.unwrap();
    assert!(init.capabilities.projects.github);
    // Without git, nothing can be made.
    let plain = TestServer::start().await.unwrap();
    let mut c = plain.raw_client(ac_server::PeerInfo::trusted_local());
    let init = c.initialize(None).await.unwrap();
    assert!(!init.capabilities.projects.create);
    assert!(!init.capabilities.workspace.push);
}

#[tokio::test(start_paused = true)]
async fn a_project_from_a_url_in_each_case() {
    let r = Remote::new();
    let bare = other_bare(&r);
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let key = bare.to_str().unwrap().trim_end_matches(".git").to_owned();

    // 4. Cloned into `[projects] dir`, named after the URL.
    let made = c
        .request("project/create", json!({"url": bare}))
        .await
        .unwrap()["project"]
        .clone();
    let root = r.base.join("code/other");
    assert_eq!(made["root"], root.to_str().unwrap());
    assert_eq!(made["name"], "other");
    assert_eq!(made["git"], true);
    assert_eq!(made["remote"]["key"], key.as_str());
    assert_eq!(made["remote"]["url"], bare.to_str().unwrap());
    assert!(root.join("README.md").exists());
    let ev = c.until("project.changed").await.unwrap();
    let data = data_of(ev.last().unwrap());
    assert_eq!(data["reason"], "added");
    assert_eq!(data["project"]["remote"]["key"], key.as_str());

    // 1. The same repository by another URL form: the project, unarchived.
    c.request(
        "project/update",
        json!({"project_id": made["id"], "archived": true}),
    )
    .await
    .unwrap();
    let again = c
        .request(
            "project/create",
            json!({"url": format!("file://{}", bare.display())}),
        )
        .await
        .unwrap()["project"]
        .clone();
    assert_eq!(again["id"], made["id"]);
    assert_eq!(again.get("archived"), None);

    // 2. A clone already in the directory: added, not cloned again.
    c.request("project/remove", json!({"project_id": made["id"]}))
        .await
        .unwrap();
    std::fs::write(root.join("kept.txt"), "kept\n").unwrap();
    let added = c
        .request("project/create", json!({"url": bare}))
        .await
        .unwrap()["project"]
        .clone();
    assert_ne!(added["id"], made["id"]);
    assert_eq!(added["root"], root.to_str().unwrap());
    assert!(root.join("kept.txt").exists());

    // 3. Something else in the directory: conflict.
    c.request("project/remove", json!({"project_id": added["id"]}))
        .await
        .unwrap();
    let busy = r.base.join("code/busy");
    std::fs::create_dir_all(&busy).unwrap();
    std::fs::write(busy.join("x"), "x").unwrap();
    let e = c
        .request("project/create", json!({"url": bare, "name": "busy"}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::CONFLICT);

    // The test project's own repository is found by its remote.
    let own = c
        .request("project/create", json!({"url": r.bare}))
        .await
        .unwrap()["project"]
        .clone();
    assert_eq!(own["id"], ts.project.id.as_str());
}

/// A git that fails every clone, printing the URL it was given with its
/// credentials, after making a little of the target directory.
fn failing_clone_server(r: &Remote) -> ac_server::testing::TestServerBuilder {
    let git = r.script(
        "fake-git",
        "for a in \"$@\"; do last=$a; done\n\
         case \"$*\" in *' clone '*)\n\
           mkdir -p \"$last/.git\"\n\
           echo \"fatal: could not read from https://alice:hunter2@example.invalid/x.git\" >&2\n\
           echo \"fatal: Authentication failed for alice using hunter2\" >&2\n\
           exit 128 ;;\n\
         esac\n\
         exec git \"$@\"",
    );
    let options = WorkspaceOptions {
        git: GitConfig {
            program: git,
            env: r.repo.git.env.clone(),
        },
        fs: FsLimits {
            global_gitignore: false,
            ..FsLimits::default()
        },
    };
    TestServer::builder()
        .project_root(r.repo.root.to_string_lossy().into_owned())
        .workspace(Arc::new(GitWorkspace::new(&r.repo.data, options)))
        .limits(r.limits(None))
        .home_dir(r.home.to_string_lossy().into_owned())
}

#[tokio::test(start_paused = true)]
async fn a_failing_clone_leaves_nothing_and_shows_no_credentials() {
    let r = Remote::new();
    let ts = failing_clone_server(&r).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let before = listed(&mut c).await;
    let e = c
        .request(
            "project/create",
            json!({"url": "https://alice:hunter2@example.invalid/x.git"}),
        )
        .await
        .unwrap_err();
    let err = e.rpc().unwrap();
    assert_eq!(err.code, ErrorCode::INVALID_STATE);
    let shown = serde_json::to_string(err).unwrap();
    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(!shown.contains("alice"), "{shown}");
    let detail = err.data.as_ref().unwrap().detail.as_ref().unwrap();
    assert!(detail.contains("Authentication failed"), "{detail}");
    // The directory the call made (and the projects directory it made for
    // it) is gone, and nothing was added.
    assert!(!r.base.join("code").exists());
    assert_eq!(listed(&mut c).await, before);
}

#[tokio::test(start_paused = true)]
async fn a_project_from_a_name_of_each_kind() {
    let r = Remote::new();
    let hub = r.base.join("hub.git");
    r.git_in(&r.base, &["init", "-q", "--bare", "hub.git"]);
    let log = r.base.join("gh.log");
    let gh = r.script(
        "gh",
        &format!(
            "echo \"$@\" >> {log}\n\
             git remote add origin {hub} && git push -q -u origin HEAD",
            log = log.display(),
            hub = hub.display()
        ),
    );
    let ts = r.server(r.limits(Some(&gh))).start().await.unwrap();
    let mut c = ts.client().await.unwrap();

    // local (the default): a git repository with no remote.
    let p = c
        .request("project/create", json!({"name": "fresh"}))
        .await
        .unwrap()["project"]
        .clone();
    let fresh = r.base.join("code/fresh");
    assert_eq!(p["root"], fresh.to_str().unwrap());
    assert!(fresh.join(".git").is_dir());
    assert_eq!(p["git"], true);
    assert_eq!(p.get("remote"), None);

    // none: a plain directory, under `~/`.
    let p = c
        .request(
            "project/create",
            json!({"name": "notes", "repository": "none", "directory": "~/elsewhere"}),
        )
        .await
        .unwrap()["project"]
        .clone();
    let notes = r.home.join("elsewhere/notes");
    assert_eq!(p["root"], notes.to_str().unwrap());
    assert!(notes.is_dir() && !notes.join(".git").exists());
    assert_eq!(p["git"], false);

    // github: `gh repo create`, private unless asked, with a first commit.
    let p = c
        .request(
            "project/create",
            json!({"name": "hubbed", "repository": "github"}),
        )
        .await
        .unwrap()["project"]
        .clone();
    let dir = r.base.join("code/hubbed");
    assert_eq!(
        p["remote"]["key"],
        hub.to_str().unwrap().trim_end_matches(".git")
    );
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        calls.contains(&format!(
            "repo create hubbed --private --source {} --remote origin --push",
            dir.display()
        )),
        "{calls}"
    );
    assert_eq!(
        r.git_in(&dir, &["log", "--format=%s"]).trim(),
        "Initial commit"
    );
    c.request(
        "project/create",
        json!({"name": "open", "repository": "github", "visibility": "public"}),
    )
    .await
    .unwrap();
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(calls.contains("repo create open --public"), "{calls}");

    // An existing directory, a bad name.
    let e = c
        .request("project/create", json!({"name": "fresh"}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::CONFLICT);
    for bad in ["../x", ".hidden", "-x", ""] {
        let e = c
            .request("project/create", json!({"name": bad}))
            .await
            .unwrap_err();
        assert_eq!(code(&e), ErrorCode::INVALID_PARAMS, "{bad}");
    }
    let e = c
        .request(
            "project/create",
            json!({"name": "has space", "repository": "github"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::INVALID_PARAMS);
    let e = c
        .request(
            "project/create",
            json!({"name": "rel", "directory": "code"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::INVALID_PARAMS);
}

#[tokio::test(start_paused = true)]
async fn a_failing_gh_leaves_no_directory_and_no_project() {
    let r = Remote::new();
    let gh = r.script(
        "gh",
        "echo 'HTTP 401: Bad credentials (https://api.github.com/user/repos)' >&2; exit 1",
    );
    let ts = r.server(r.limits(Some(&gh))).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let before = listed(&mut c).await;
    let e = c
        .request(
            "project/create",
            json!({"name": "nope", "repository": "github"}),
        )
        .await
        .unwrap_err();
    let err = e.rpc().unwrap();
    assert_eq!(err.code, ErrorCode::INVALID_STATE);
    let detail = err.data.as_ref().unwrap().detail.as_ref().unwrap();
    assert!(detail.contains("Bad credentials"), "{detail}");
    assert!(!r.base.join("code").exists());
    assert_eq!(listed(&mut c).await, before);
    // Without `gh`, a GitHub repository is unsupported.
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let e = c
        .request(
            "project/create",
            json!({"name": "nope", "repository": "github"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::UNSUPPORTED);
}

#[tokio::test(start_paused = true)]
async fn every_project_shows_its_remote() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let key = r.bare.to_str().unwrap().trim_end_matches(".git").to_owned();
    // project/list.
    let projects = listed(&mut c).await;
    let own = projects
        .iter()
        .find(|p| p["id"] == ts.project.id.as_str())
        .unwrap();
    assert_eq!(own["remote"]["key"], key.as_str());
    // A change of remote is seen, and credentials never are.
    r.git_in(
        &r.repo.root,
        &[
            "remote",
            "set-url",
            "origin",
            "https://bob:s3cret@github.com/Me/App.git",
        ],
    );
    let projects = listed(&mut c).await;
    let own = projects
        .iter()
        .find(|p| p["id"] == ts.project.id.as_str())
        .unwrap();
    assert_eq!(own["remote"]["key"], "github.com/Me/App");
    assert_eq!(own["remote"]["url"], "https://github.com/Me/App.git");
    assert!(!own.to_string().contains("s3cret"));
    // project/add, and the project.changed it publishes.
    let clone = r.base.join("clone");
    r.git_in(&r.base, &["clone", "-q", r.bare.to_str().unwrap(), "clone"]);
    let added = c
        .request("project/add", json!({"root": clone}))
        .await
        .unwrap()["project"]
        .clone();
    assert_eq!(added["remote"]["key"], key.as_str());
    let ev = c.until("project.changed").await.unwrap();
    let data = data_of(ev.last().unwrap());
    assert_eq!(data["project"]["remote"]["key"], key.as_str());
    // A directory without git has none.
    let plain = r.base.join("plain");
    std::fs::create_dir(&plain).unwrap();
    let p = c
        .request("project/add", json!({"root": plain}))
        .await
        .unwrap()["project"]
        .clone();
    assert_eq!(p.get("remote"), None);
}

#[tokio::test(start_paused = true)]
async fn invalid_github_owners_are_rejected_before_creating_a_directory() {
    let r = Remote::new();
    let gh = r.script("gh", "exit 0");
    let ts = r.server(r.limits(Some(&gh))).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    for owner in ["", "../org", "a/b", "--help", "a b", "a:b"] {
        let err = c
            .request(
                "project/create",
                json!({
                    "name":"tool", "repository":"github", "github_owner":owner
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(code(&err), ErrorCode::INVALID_PARAMS);
    }
    assert!(!r.base.join("code").exists());
    let err = c
        .request("project/github_owners", json!({}))
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::INTERNAL_ERROR);
}
