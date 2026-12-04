//! A project's archived flag and position: absent until set, set only by
//! `set_project_archived` and `set_project_positions`, kept across reopening
//! and by the other project writes.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::ProjectId;
use ac_store::{Error, Store};
use common::*;

async fn new_projects_are_unarchived_and_unplaced(store: Store) {
    let mut claims = project();
    claims.archived = true;
    claims.position = Some(3);
    store.insert_project(claims.clone()).await.unwrap();
    let got = store.project(claims.id.clone()).await.unwrap().unwrap();
    assert!(!got.archived);
    assert_eq!(got.position, None);
}

async fn archive_and_unarchive(store: Store) {
    let p = project();
    store.insert_project(p.clone()).await.unwrap();

    let archived = store
        .set_project_archived(p.id.clone(), true)
        .await
        .unwrap();
    assert!(archived.archived);
    assert_eq!(archived.root, p.root);
    assert_eq!(
        store.project(p.id.clone()).await.unwrap(),
        Some(archived.clone())
    );
    assert_eq!(
        store.project_by_root(p.root.clone()).await.unwrap(),
        Some(archived.clone())
    );
    // Archived projects are still listed.
    assert_eq!(store.projects().await.unwrap(), vec![archived.clone()]);
    // Setting the same value again succeeds and changes nothing.
    assert_eq!(
        store
            .set_project_archived(p.id.clone(), true)
            .await
            .unwrap(),
        archived
    );

    // The other project writes leave the flag and the position alone.
    store
        .set_project_positions(vec![(p.id.clone(), 7)])
        .await
        .unwrap();
    store.set_project_trusted(p.id.clone(), true).await.unwrap();
    let mut renamed = p.clone();
    renamed.name = "renamed".into();
    store.update_project(renamed).await.unwrap();
    let got = store.project(p.id.clone()).await.unwrap().unwrap();
    assert!(got.archived && got.trusted);
    assert_eq!(got.position, Some(7));
    assert_eq!(got.name, "renamed");

    let back = store
        .set_project_archived(p.id.clone(), false)
        .await
        .unwrap();
    assert!(!back.archived);
    assert_eq!(back.position, Some(7));
}

async fn positions_are_set_together(store: Store) {
    let (a, b, c) = (project(), project(), project());
    for p in [&a, &b, &c] {
        store.insert_project(p.clone()).await.unwrap();
    }
    let all = store
        .set_project_positions(vec![(c.id.clone(), 0), (a.id.clone(), 1)])
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    let pos = |id: &ProjectId| all.iter().find(|p| &p.id == id).unwrap().position;
    assert_eq!(
        (pos(&a.id), pos(&b.id), pos(&c.id)),
        (Some(1), None, Some(0))
    );
    assert_eq!(store.projects().await.unwrap(), all);
}

async fn an_unknown_project_changes_nothing(store: Store) {
    let p = project();
    store.insert_project(p.clone()).await.unwrap();
    let err = store
        .set_project_positions(vec![(p.id.clone(), 0), (ProjectId::generate(), 1)])
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::NotFound {
                kind: "project",
                ..
            }
        ),
        "{err:?}"
    );
    // One transaction: the known project kept its (absent) position.
    assert_eq!(
        store.project(p.id.clone()).await.unwrap().unwrap().position,
        None
    );

    let err = store
        .set_project_archived(ProjectId::generate(), true)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::NotFound {
                kind: "project",
                ..
            }
        ),
        "{err:?}"
    );
}

both!(
    new_projects_are_unarchived_and_unplaced,
    archive_and_unarchive,
    positions_are_set_together,
    an_unknown_project_changes_nothing,
);

#[tokio::test]
async fn archived_and_position_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let store = Store::open(&path).await.unwrap();
    let p = project();
    store.insert_project(p.clone()).await.unwrap();
    store
        .set_project_archived(p.id.clone(), true)
        .await
        .unwrap();
    store
        .set_project_positions(vec![(p.id.clone(), u32::MAX)])
        .await
        .unwrap();
    drop(store);

    let store = Store::open(&path).await.unwrap();
    let got = store.project(p.id).await.unwrap().unwrap();
    assert!(got.archived);
    assert_eq!(got.position, Some(u32::MAX));
}

/// A file written at schema version 3 opens at the current version with
/// every project unarchived, without a position, and its trust kept.
#[tokio::test]
async fn upgrade_from_version_3_leaves_projects_unarchived_and_unplaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    drop(Store::open(&path).await.unwrap());
    {
        // Turn the fresh file back into a version 3 database.
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "ALTER TABLE project DROP COLUMN archived;
             ALTER TABLE project DROP COLUMN position;
             INSERT INTO project VALUES ('prj_old1', '/old/one', 'one', 1, 5, 1);
             INSERT INTO project VALUES ('prj_old2', '/old/two', 'two', 0, 6, 0);
             PRAGMA user_version = 3;",
        )
        .unwrap();
    }
    let store = Store::open(&path).await.unwrap();
    let projects = store.projects().await.unwrap();
    assert_eq!(projects.len(), 2);
    assert!(projects.iter().all(|p| !p.archived && p.position.is_none()));
    assert_eq!(projects[0].root, "/old/one");
    assert!(projects[0].trusted);
    assert!(!projects[1].trusted);
}
