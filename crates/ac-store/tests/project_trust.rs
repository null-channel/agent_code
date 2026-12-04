//! The project trusted flag: untrusted by default, set only by
//! `set_project_trusted`, kept across reopening, never carried over to a
//! project added again at the same root.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::ProjectId;
use ac_store::{Error, Store};
use common::*;

async fn default_is_untrusted(store: Store) {
    let p = project();
    store.insert_project(p.clone()).await.unwrap();
    let got = store.project(p.id.clone()).await.unwrap().unwrap();
    assert!(!got.trusted);
    assert!(!got.local_config);
    assert_eq!(got, p);

    // Inserting a value that claims trust does not grant it.
    let mut claims = project();
    claims.trusted = true;
    claims.local_config = true;
    store.insert_project(claims.clone()).await.unwrap();
    let got = store.project(claims.id.clone()).await.unwrap().unwrap();
    assert!(!got.trusted);
    assert!(!got.local_config);
}

async fn set_and_clear(store: Store) {
    let p = project();
    store.insert_project(p.clone()).await.unwrap();

    let trusted = store.set_project_trusted(p.id.clone(), true).await.unwrap();
    assert!(trusted.trusted);
    assert_eq!(trusted.root, p.root);
    assert_eq!(
        store.project(p.id.clone()).await.unwrap(),
        Some(trusted.clone())
    );
    assert_eq!(store.projects().await.unwrap(), vec![trusted.clone()]);
    assert_eq!(
        store.project_by_root(p.root.clone()).await.unwrap(),
        Some(trusted.clone())
    );

    // Setting the same value again succeeds and changes nothing.
    assert_eq!(
        store.set_project_trusted(p.id.clone(), true).await.unwrap(),
        trusted
    );

    // `update_project` leaves the flag alone, whatever its value says.
    let mut renamed = p.clone();
    renamed.name = "renamed".into();
    renamed.trusted = false;
    store.update_project(renamed).await.unwrap();
    let got = store.project(p.id.clone()).await.unwrap().unwrap();
    assert!(got.trusted);
    assert_eq!(got.name, "renamed");

    let cleared = store
        .set_project_trusted(p.id.clone(), false)
        .await
        .unwrap();
    assert!(!cleared.trusted);
    assert!(!store.project(p.id).await.unwrap().unwrap().trusted);
}

async fn unknown_project_is_not_found(store: Store) {
    let err = store
        .set_project_trusted(ProjectId::generate(), true)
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

async fn remove_and_add_again_is_untrusted(store: Store) {
    let p = project();
    store.insert_project(p.clone()).await.unwrap();
    store.set_project_trusted(p.id.clone(), true).await.unwrap();
    store.remove_project(p.id.clone()).await.unwrap();

    // Same root, same id even: trust is not carried over.
    store.insert_project(p.clone()).await.unwrap();
    assert!(!store.project(p.id.clone()).await.unwrap().unwrap().trusted);

    // Same root, new id.
    store.set_project_trusted(p.id.clone(), true).await.unwrap();
    store.remove_project(p.id.clone()).await.unwrap();
    let mut again = project();
    again.root = p.root.clone();
    store.insert_project(again.clone()).await.unwrap();
    let got = store.project_by_root(p.root).await.unwrap().unwrap();
    assert_eq!(got.id, again.id);
    assert!(!got.trusted);
}

both!(
    default_is_untrusted,
    set_and_clear,
    unknown_project_is_not_found,
    remove_and_add_again_is_untrusted,
);

#[tokio::test]
async fn trust_survives_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let store = Store::open(&path).await.unwrap();
    let trusted = project();
    let untrusted = project();
    store.insert_project(trusted.clone()).await.unwrap();
    store.insert_project(untrusted.clone()).await.unwrap();
    store
        .set_project_trusted(trusted.id.clone(), true)
        .await
        .unwrap();
    drop(store);

    let store = Store::open(&path).await.unwrap();
    assert!(store.project(trusted.id).await.unwrap().unwrap().trusted);
    assert!(!store.project(untrusted.id).await.unwrap().unwrap().trusted);
}

/// A file written at schema version 2 opens at the current version with
/// every project untrusted and readable.
#[tokio::test]
async fn upgrade_from_version_2_leaves_projects_untrusted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    drop(Store::open(&path).await.unwrap());
    {
        // Turn the fresh file back into a version 2 database.
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "ALTER TABLE project DROP COLUMN trusted;
             ALTER TABLE project DROP COLUMN archived;
             ALTER TABLE project DROP COLUMN position;
             INSERT INTO project VALUES ('prj_old1', '/old/one', 'one', 1, 5);
             INSERT INTO project VALUES ('prj_old2', '/old/two', 'two', 0, 6);
             PRAGMA user_version = 2;",
        )
        .unwrap();
    }
    let store = Store::open(&path).await.unwrap();
    let projects = store.projects().await.unwrap();
    assert_eq!(projects.len(), 2);
    assert!(projects.iter().all(|p| !p.trusted));
    assert_eq!(projects[0].root, "/old/one");
}
