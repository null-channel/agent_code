//! The relay and git together: a machine's project with its remote, a
//! repository cloned on a machine, and a push of a session there, all asked
//! of the near server. The remotes are local bare repositories.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

use crate::git_common::Remote;
use crate::relay_support::{HOST, create_in, near_server, projects, wait_status};
use ac_protocol::events::EventPayload;
use ac_protocol::model::{MachineStatus, Project};
use ac_protocol::{ErrorCode, MachineId};
use ac_server::testing::{MemoryMachines, TestClient, TestServer};
use serde_json::json;

struct Pair {
    far: TestServer,
    near: TestServer,
    mid: MachineId,
}

/// A near server relaying a far one whose project is `r`'s checkout.
async fn pair(r: &Remote) -> Pair {
    pair_with_gh(r, None).await
}

async fn pair_with_gh(r: &Remote, gh: Option<&std::path::Path>) -> Pair {
    let net = MemoryMachines::new();
    let far = r
        .server(r.limits(gh))
        .maintenance_off()
        .start()
        .await
        .unwrap();
    net.serve(HOST, &far.server);
    let near = near_server(&net, None).await;
    let mut c = near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let v = c
        .request("machine/add", json!({"ssh": {"host": HOST}}))
        .await
        .unwrap();
    let mid: MachineId = serde_json::from_value(v["machine"]["id"].clone()).unwrap();
    wait_status(&mut c, &mid, MachineStatus::Connected).await;
    Pair { far, near, mid }
}

/// The key of `r`'s bare `origin`: its path without the final `.git`.
fn key_of(r: &Remote) -> String {
    let path = r.bare.to_string_lossy();
    path.strip_suffix(".git").unwrap_or(&path).to_owned()
}

fn on_machine<'a>(ps: &'a [Project], mid: &MachineId) -> Vec<&'a Project> {
    ps.iter()
        .filter(|p| p.machine_id.as_ref() == Some(mid))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_machines_project_is_listed_with_its_remote_and_a_session_there_is_pushed() {
    let r = Remote::new();
    let t = pair(&r).await;
    let mut c = t.near.client().await.unwrap();

    let ps = projects(&mut c).await;
    let theirs = on_machine(&ps, &t.mid);
    assert_eq!(theirs.len(), 1);
    let far_project = theirs[0].clone();
    assert_eq!(far_project.id, t.far.project.id);
    let remote = far_project.remote.clone().expect("the machine's remote");
    assert_eq!(remote.key, key_of(&r));
    // This server's own project is in no repository.
    assert!(
        ps.iter()
            .any(|p| p.machine_id.is_none() && p.remote.is_none())
    );

    let s = create_in(&mut c, &far_project).await;
    c.request("session/subscribe", json!({"session_id": s.id}))
        .await
        .unwrap();
    r.repo.write("made-there.txt", "1\n");
    let st = c
        .request("workspace/status", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert_eq!(
        (st["git"].clone(), st["changed"].clone()),
        (json!(true), json!(1))
    );
    assert_eq!(st["remote"]["key"], json!(remote.key));

    let p = c
        .request("workspace/push", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert_eq!(p["pushed"], true);
    let head = r.git_in(&r.repo.root, &["rev-parse", "HEAD"]);
    assert_eq!(r.remote_head("main").unwrap(), head.trim());
    // The push is in the session's events, which come through the relay.
    let events = c.until("workspace.pushed").await.unwrap();
    match &events.last().unwrap().payload {
        EventPayload::WorkspacePushed(d) => {
            assert!(d.pushed);
            assert_eq!(d.branch, "main");
            assert_eq!(d.commit.as_deref(), Some(head.trim()));
        }
        other => panic!("{other:?}"),
    }
}

/// `project/create {url, machine_id}`: the repository is checked out on
/// the machine, the new project is listed here with the machine and the
/// remote, and asking again returns it.
#[tokio::test(start_paused = true)]
async fn a_repository_is_cloned_on_a_machine_once() {
    let r = Remote::new();
    let other = Remote::new();
    let t = pair(&r).await;
    let mut c = t.near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let url = other.bare.to_string_lossy().into_owned();

    let v = c
        .request(
            "project/create",
            json!({"url": url, "name": "second", "machine_id": t.mid}),
        )
        .await
        .unwrap();
    let made: Project = serde_json::from_value(v["project"].clone()).unwrap();
    assert_eq!(made.machine_id.as_ref(), Some(&t.mid));
    assert_eq!(made.name, "second");
    assert_eq!(made.remote.as_ref().unwrap().key, key_of(&other));
    // On the machine, under its projects directory.
    let root = r.base.join("code").join("second");
    assert_eq!(made.root, root.to_string_lossy());
    assert!(root.join(".git").exists());

    // The machine's feed says so here, with the machine on it.
    let events = c
        .events_until(|e| match &e.payload {
            EventPayload::ProjectChanged(d) => d.project.id == made.id,
            _ => false,
        })
        .await
        .unwrap();
    match &events.last().unwrap().payload {
        EventPayload::ProjectChanged(d) => {
            assert_eq!(d.project.machine_id.as_ref(), Some(&t.mid));
        }
        other => panic!("{other:?}"),
    }
    let ps = projects(&mut c).await;
    assert_eq!(on_machine(&ps, &t.mid).len(), 2);

    // Asked again: the same project, nothing cloned twice.
    let again = c
        .request("project/create", json!({"url": url, "machine_id": t.mid}))
        .await
        .unwrap();
    assert_eq!(again["project"]["id"], json!(made.id));
    assert_eq!(on_machine(&projects(&mut c).await, &t.mid).len(), 2);

    // A session starts in it through this server.
    let s = create_in(&mut c, &made).await;
    assert_eq!(s.project_id, made.id);
}

/// This server has no git here (its test workspace): creating a project on
/// it is refused, while the machine, which has, is asked by `machine_id`.
#[tokio::test(start_paused = true)]
async fn each_computer_answers_for_what_it_can_do() {
    let r = Remote::new();
    let t = pair(&r).await;
    let mut c: TestClient = t.near.client().await.unwrap();
    let e = c
        .request("project/create", json!({"name": "here"}))
        .await
        .unwrap_err();
    assert_eq!(e.rpc().unwrap().code, ErrorCode::UNSUPPORTED);
    let v = c
        .request(
            "project/create",
            json!({"name": "there", "repository": "none", "machine_id": t.mid}),
        )
        .await
        .unwrap();
    assert_eq!(v["project"]["machine_id"], json!(t.mid));
    assert!(v["project"].get("remote").is_none());
    assert!(r.base.join("code").join("there").is_dir());

    // The machine's capabilities are on the machine, for clients to read.
    let m = c.request("machine/list", json!({})).await.unwrap();
    let caps = &m["machines"][0]["capabilities"];
    assert_eq!(caps["projects"]["create"], true);
    assert_eq!(caps["workspace"]["push"], true);
}

#[tokio::test(start_paused = true)]
async fn github_owners_and_creation_use_the_selected_machine() {
    let r = Remote::new();
    let gh = r.script("gh", r#"
case "$1 $2" in
  "api graphql")
    [ "$3" = "--paginate" ] || exit 1
    echo '{"data":{"viewer":{"login":"me","organizations":{"nodes":[{"login":"zoo","viewerCanCreateRepositories":true},{"login":"read-only","viewerCanCreateRepositories":false}]}}}}'
    echo '{"data":{"viewer":{"login":"me","organizations":{"nodes":[{"login":"Acme","viewerCanCreateRepositories":true},{"login":"zoo","viewerCanCreateRepositories":true}]}}}}'
    ;;
  "repo create")
    [ "$3" = "Acme/tool" ] && [ "$4" = "--public" ] || exit 1
    git remote add origin https://github.com/Acme/tool.git
    ;;
  *) exit 1 ;;
esac"#);
    let t = pair_with_gh(&r, Some(&gh)).await;
    let mut c = t.near.client().await.unwrap();
    let owners = c
        .request("project/github_owners", json!({"machine_id": t.mid}))
        .await
        .unwrap();
    assert_eq!(
        owners,
        json!({"login":"me", "organizations":["Acme","zoo"]})
    );
    let params = json!({"machine_id": t.mid, "name":"tool", "repository":"github",
        "github_owner":"Acme", "visibility":"public", "idempotency_key":"create-tool"});
    let made = c.request("project/create", params.clone()).await.unwrap();
    assert_eq!(made["project"]["name"], "tool");
    assert_eq!(made["project"]["root"], json!(r.base.join("code/tool")));
    assert_eq!(
        made["project"]["remote"]["url"],
        "https://github.com/Acme/tool.git"
    );
    assert_eq!(c.request("project/create", params).await.unwrap(), made);
}
