//! The projects' order and archived flag: `project/list` order,
//! `project/update`, `project/reorder`, `~/` in `project/add`, unarchiving a
//! project when it is used again, and the scopes of the new methods.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "common/project.rs"]
mod project;

use ac_protocol::events::{EventPayload, ProjectChangeReason};
use ac_protocol::methods::{
    AuthTokenCreate, AuthTokenCreateParams, ProjectAdd, ProjectAddParams, ProjectBrowse,
    ProjectBrowseParams, ProjectList, ProjectListParams, ProjectReorder, ProjectReorderParams,
    ProjectUpdate, ProjectUpdateParams, ServerSubscribe, ServerSubscribeParams,
};
use ac_protocol::model::{Project, Scope};
use ac_protocol::{ErrorCode, ProjectId};
use ac_server::PeerInfo;
use ac_server::testing::{TestClient, TestError, TestServer};
use project::*;

fn code(e: &TestError) -> ErrorCode {
    e.rpc().expect("an rpc error").code
}

async fn add_named(c: &mut TestClient, root: &Root, name: &str) -> Project {
    c.call::<ProjectAdd>(ProjectAddParams {
        machine_id: None,
        root: root.root(),
        name: Some(name.into()),
        idempotency_key: None,
    })
    .await
    .unwrap()
    .project
}

async fn list(c: &mut TestClient) -> Vec<Project> {
    c.call::<ProjectList>(ProjectListParams {})
        .await
        .unwrap()
        .projects
}

fn names(projects: &[Project]) -> Vec<&str> {
    projects.iter().map(|p| p.name.as_str()).collect()
}

async fn archive(
    c: &mut TestClient,
    id: &ProjectId,
    archived: bool,
    key: Option<&str>,
) -> Result<Project, TestError> {
    c.call::<ProjectUpdate>(ProjectUpdateParams {
        project_id: id.clone(),
        archived: Some(archived),
        idempotency_key: key.map(str::to_owned),
    })
    .await
    .map(|r| r.project)
}

async fn reorder(c: &mut TestClient, ids: &[&ProjectId]) -> Result<Vec<Project>, TestError> {
    c.call::<ProjectReorder>(ProjectReorderParams {
        project_ids: ids.iter().map(|i| (*i).clone()).collect(),
        idempotency_key: None,
    })
    .await
    .map(|r| r.projects)
}

async fn subscribed(ts: &TestServer) -> TestClient {
    let mut c = ts.client().await.unwrap();
    c.call::<ServerSubscribe>(ServerSubscribeParams {})
        .await
        .unwrap();
    c
}

/// Every `project.changed` published before a marker: archiving and
/// unarchiving `marker` (which must be unarchived and is left so), whose
/// own events end the collection. The feed is ordered, so this is exactly
/// what was published before.
async fn changes_before_marker(
    c: &mut TestClient,
    marker: &ProjectId,
) -> Vec<(ProjectId, ProjectChangeReason, Project)> {
    archive(c, marker, true, None).await.unwrap();
    let mut seen = Vec::new();
    loop {
        let events = c.until("project.changed").await.unwrap();
        let Some(EventPayload::ProjectChanged(d)) = events.last().map(|e| e.payload.clone()) else {
            panic!("no project.changed")
        };
        let reason = d.reason.clone().unwrap();
        if &d.project.id == marker && reason == ProjectChangeReason::Updated {
            break;
        }
        seen.push((d.project.id.clone(), reason, d.project));
    }
    archive(c, marker, false, None).await.unwrap();
    c.until("project.changed").await.unwrap();
    seen
}

#[tokio::test]
async fn the_list_is_by_position_then_by_name_with_archived_projects_included() {
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let (rb, ra, rc, rd) = (Root::new(), Root::new(), Root::new(), Root::new());
    let b = add_named(&mut c, &rb, "b").await;
    let a = add_named(&mut c, &ra, "a").await;
    let cc = add_named(&mut c, &rc, "c").await;
    // Nothing arranged yet: by name.
    let l = list(&mut c).await;
    assert_eq!(names(&l), ["a", "b", "c", "test"]);
    assert!(l.iter().all(|p| p.position.is_none() && !p.archived));

    // Archived projects are listed, marked.
    archive(&mut c, &b.id, true, None).await.unwrap();
    let l = list(&mut c).await;
    assert_eq!(names(&l), ["a", "b", "c", "test"]);
    assert!(l[1].archived);

    // Arranged: by position; a project added later has none and follows.
    reorder(&mut c, &[&cc.id]).await.unwrap();
    let late = add_named(&mut c, &rd, "aa").await;
    assert_eq!(late.position, None);
    let l = list(&mut c).await;
    assert_eq!(names(&l), ["c", "a", "b", "test", "aa"]);
    let positions: Vec<Option<u32>> = l.iter().map(|p| p.position).collect();
    assert_eq!(positions, [Some(0), Some(1), Some(2), Some(3), None]);
    assert_eq!(l[1].id, a.id);
}

#[tokio::test]
async fn update_archives_once_announces_real_changes_and_honours_its_key() {
    let ts = TestServer::start().await.unwrap();
    let mut c = subscribed(&ts).await;
    let r = Root::new();
    let p = add_named(&mut c, &r, "p").await;
    c.until("project.changed").await.unwrap();

    let archived = archive(&mut c, &p.id, true, None).await.unwrap();
    assert!(archived.archived);
    let events = c.until("project.changed").await.unwrap();
    match &events.last().unwrap().payload {
        EventPayload::ProjectChanged(d) => {
            assert_eq!(d.project.id, p.id);
            assert!(d.project.archived && !d.removed);
            assert_eq!(d.reason, Some(ProjectChangeReason::Updated));
        }
        other => panic!("{other:?}"),
    }
    // The value it already has: succeeds, announces nothing.
    assert!(archive(&mut c, &p.id, true, None).await.unwrap().archived);
    // Nothing given: the project as it is.
    let same = c
        .call::<ProjectUpdate>(ProjectUpdateParams {
            project_id: p.id.clone(),
            archived: None,
            idempotency_key: None,
        })
        .await
        .unwrap()
        .project;
    assert!(same.archived);
    assert!(
        changes_before_marker(&mut c, &ts.project.id)
            .await
            .is_empty()
    );

    // Unknown: not found.
    let err = archive(&mut c, &ProjectId::generate(), true, None)
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::NOT_FOUND);

    // A repeat with the same key returns the first result and changes
    // nothing.
    let first = archive(&mut c, &p.id, false, Some("unarchive-once"))
        .await
        .unwrap();
    assert!(!first.archived);
    c.until("project.changed").await.unwrap();
    archive(&mut c, &p.id, true, None).await.unwrap();
    c.until("project.changed").await.unwrap();
    let again = archive(&mut c, &p.id, false, Some("unarchive-once"))
        .await
        .unwrap();
    assert_eq!(again, first);
    let now = list(&mut c).await;
    assert!(now.iter().find(|x| x.id == p.id).unwrap().archived);
    assert!(
        changes_before_marker(&mut c, &ts.project.id)
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn reorder_places_the_listed_then_the_rest_and_announces_only_moves() {
    let ts = TestServer::start().await.unwrap();
    let mut c = subscribed(&ts).await;
    let roots: Vec<Root> = (0..4).map(|_| Root::new()).collect();
    let mut ps = Vec::new();
    for (r, n) in roots.iter().zip(["a", "b", "c", "d"]) {
        ps.push(add_named(&mut c, r, n).await);
    }
    let (a, b, cc, d) = (&ps[0], &ps[1], &ps[2], &ps[3]);
    let t = ts.project.clone();
    changes_before_marker(&mut c, &t.id).await;

    // A partial list: the others follow in the order they had.
    let got = reorder(&mut c, &[&cc.id, &a.id]).await.unwrap();
    assert_eq!(names(&got), ["c", "a", "b", "d", "test"]);
    let positions: Vec<Option<u32>> = got.iter().map(|p| p.position).collect();
    assert_eq!(positions, [Some(0), Some(1), Some(2), Some(3), Some(4)]);
    assert_eq!(got, list(&mut c).await);
    // Every project moved (from no position to one).
    let moved = changes_before_marker(&mut c, &t.id).await;
    assert_eq!(moved.len(), 5, "{moved:?}");
    assert!(
        moved
            .iter()
            .all(|(_, r, p)| *r == ProjectChangeReason::Reordered && p.position.is_some())
    );

    // The same order again: nothing moves, nothing is announced.
    reorder(&mut c, &[&cc.id, &a.id]).await.unwrap();
    assert!(changes_before_marker(&mut c, &t.id).await.is_empty());

    // Only those whose position changed are announced.
    let got = reorder(&mut c, &[&a.id]).await.unwrap();
    assert_eq!(names(&got), ["a", "c", "b", "d", "test"]);
    let mut moved: Vec<ProjectId> = changes_before_marker(&mut c, &t.id)
        .await
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    moved.sort();
    let mut want = vec![a.id.clone(), cc.id.clone()];
    want.sort();
    assert_eq!(moved, want);

    // A repeated or unknown id is invalid and changes nothing.
    let before = list(&mut c).await;
    let err = reorder(&mut c, &[&b.id, &d.id, &b.id]).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::INVALID_PARAMS);
    let ghost = ProjectId::generate();
    let err = reorder(&mut c, &[&d.id, &ghost]).await.unwrap_err();
    assert_eq!(code(&err), ErrorCode::INVALID_PARAMS);
    assert!(err.rpc().unwrap().message.contains(ghost.as_str()));
    assert_eq!(list(&mut c).await, before);
    assert!(changes_before_marker(&mut c, &t.id).await.is_empty());
}

#[tokio::test]
async fn a_repeated_reorder_key_answers_as_before_and_moves_nothing() {
    let ts = TestServer::start().await.unwrap();
    let mut c = subscribed(&ts).await;
    let (ra, rb) = (Root::new(), Root::new());
    let a = add_named(&mut c, &ra, "a").await;
    let b = add_named(&mut c, &rb, "b").await;
    let t = ts.project.clone();
    changes_before_marker(&mut c, &t.id).await;
    let keyed = || ProjectReorderParams {
        project_ids: vec![b.id.clone(), a.id.clone()],
        idempotency_key: Some("reorder-1".into()),
    };

    let first = c.call::<ProjectReorder>(keyed()).await.unwrap().projects;
    assert_eq!(names(&first), ["b", "a", "test"]);
    // Another order in between.
    let between = reorder(&mut c, &[&a.id]).await.unwrap();
    assert_eq!(names(&between), ["a", "b", "test"]);
    changes_before_marker(&mut c, &t.id).await;

    // The same call again, as a retry sends it: the first answer, and the
    // order made since stays.
    let again = c.call::<ProjectReorder>(keyed()).await.unwrap().projects;
    assert_eq!(again, first);
    assert_eq!(names(&list(&mut c).await), ["a", "b", "test"]);
    assert!(changes_before_marker(&mut c, &t.id).await.is_empty());
}

#[tokio::test]
async fn add_reads_a_leading_tilde_as_the_servers_home() {
    let home = Root::new();
    std::fs::create_dir_all(home.path().join("code/app")).unwrap();
    let ts = TestServer::builder()
        .home_dir(home.root())
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let add = |root: &str| ProjectAddParams {
        machine_id: None,
        root: root.to_owned(),
        name: None,
        idempotency_key: None,
    };
    let p = c
        .call::<ProjectAdd>(add("~/code/app"))
        .await
        .unwrap()
        .project;
    assert_eq!(p.root, format!("{}/code/app", home.root()));
    assert_eq!(p.name, "app");
    // The same directory typed absolutely is the same project.
    let same = c
        .call::<ProjectAdd>(add(&format!("{}/code/app/", home.root())))
        .await
        .unwrap()
        .project;
    assert_eq!(same.id, p.id);
    // `~` alone is the home directory.
    let h = c.call::<ProjectAdd>(add("~")).await.unwrap().project;
    assert_eq!(h.root, home.root());

    for bad in ["~bob/code", "code/app", "~/missing"] {
        let err = c.call::<ProjectAdd>(add(bad)).await.unwrap_err();
        assert_eq!(code(&err), ErrorCode::INVALID_PARAMS, "{bad}");
    }
}

#[tokio::test]
async fn a_tilde_is_refused_when_the_home_directory_is_not_known() {
    let ts = TestServer::builder()
        .server_config(ac_server::config::ServerConfig::default())
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let err = c
        .call::<ProjectAdd>(ProjectAddParams {
            machine_id: None,
            root: "~/x".into(),
            name: None,
            idempotency_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(code(&err), ErrorCode::INVALID_PARAMS);
    assert!(err.rpc().unwrap().message.contains("home directory"));
}

#[tokio::test]
async fn adding_an_archived_projects_directory_brings_it_back() {
    let ts = TestServer::start().await.unwrap();
    let mut c = subscribed(&ts).await;
    let r = Root::new();
    let p = add(&mut c, &r.root()).await;
    archive(&mut c, &p.id, true, None).await.unwrap();
    changes_before_marker(&mut c, &ts.project.id).await;

    let again = add(&mut c, &r.root()).await;
    assert_eq!(again.id, p.id);
    assert!(!again.archived);
    let changes = changes_before_marker(&mut c, &ts.project.id).await;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].0, p.id);
    assert_eq!(changes[0].1, ProjectChangeReason::Updated);
    assert!(!changes[0].2.archived);

    // Adding an unarchived project's directory announces nothing.
    add(&mut c, &r.root()).await;
    assert!(
        changes_before_marker(&mut c, &ts.project.id)
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn creating_a_session_in_an_archived_project_brings_it_back() {
    let ts = TestServer::start().await.unwrap();
    let mut c = subscribed(&ts).await;
    let r = Root::new();
    let p = add(&mut c, &r.root()).await;
    archive(&mut c, &p.id, true, None).await.unwrap();
    changes_before_marker(&mut c, &ts.project.id).await;

    create_in(&mut c, &p.id, "mock").await.unwrap();
    let changes = changes_before_marker(&mut c, &ts.project.id).await;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].0, p.id);
    assert_eq!(changes[0].1, ProjectChangeReason::Updated);
    assert!(!list(&mut c).await.iter().any(|x| x.archived));

    // A session in a project that is not archived changes nothing.
    create_in(&mut c, &p.id, "mock").await.unwrap();
    assert!(
        changes_before_marker(&mut c, &ts.project.id)
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn read_only_clients_cannot_browse_update_or_reorder() {
    let ts = TestServer::start().await.unwrap();
    let mut admin = ts.client().await.unwrap();
    let token = |scopes: Vec<Scope>| AuthTokenCreateParams {
        name: "t".into(),
        scopes,
        expires_at: None,
        idempotency_key: None,
    };
    let read = admin
        .call::<AuthTokenCreate>(token(vec![Scope::Read]))
        .await
        .unwrap()
        .secret;
    let operate = admin
        .call::<AuthTokenCreate>(token(vec![Scope::Operate]))
        .await
        .unwrap()
        .secret;
    let mut r = ts.raw_client(PeerInfo::network(None));
    r.initialize(Some(&read)).await.unwrap();
    let id = ts.project.id.clone();

    let refused = |e: TestError| {
        assert_eq!(code(&e), ErrorCode::FORBIDDEN);
        assert_eq!(
            e.rpc().unwrap().data.clone().unwrap().required_scope,
            Some(Scope::Operate)
        );
    };
    refused(
        r.call::<ProjectBrowse>(ProjectBrowseParams {
            machine_id: None,
            path: "/".into(),
            limit: None,
        })
        .await
        .unwrap_err(),
    );
    refused(archive(&mut r, &id, true, None).await.unwrap_err());
    refused(reorder(&mut r, &[&id]).await.unwrap_err());
    // Listing still works for it.
    assert_eq!(list(&mut r).await.len(), 1);

    // `operate` may.
    let mut o = ts.raw_client(PeerInfo::network(None));
    o.initialize(Some(&operate)).await.unwrap();
    let browsed = o
        .call::<ProjectBrowse>(ProjectBrowseParams {
            machine_id: None,
            path: "~/".into(),
            limit: None,
        })
        .await
        .unwrap();
    assert_eq!(
        browsed.directory,
        format!("{}/", ac_server::testing::TEST_HOME)
    );
    assert!(browsed.entries.is_empty());
    assert!(archive(&mut o, &id, true, None).await.unwrap().archived);
    assert_eq!(reorder(&mut o, &[&id]).await.unwrap().len(), 1);
}
