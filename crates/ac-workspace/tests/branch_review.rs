#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::TestRepo;

#[tokio::test]
async fn pre_metadata_worktree_uses_the_original_branch_and_checks_the_end_tree() {
    let r = TestRepo::new();
    let ws = r.ws().await;
    let old = r
        .git(&["commit-tree", "HEAD^{tree}", "-m", "agentcode checkpoint"])
        .trim()
        .to_owned();
    r.git(&["switch", "-c", "feature"]);
    r.write("edited", "one\n");
    r.git(&["add", "."]);
    r.git(&["commit", "-m", "work"]);
    let end = r
        .git(&["commit-tree", "HEAD^{tree}", "-m", "agentcode checkpoint"])
        .trim()
        .to_owned();
    let initial = Some("original".to_owned());
    let switch = ws
        .branch_switch(old.clone(), None, initial.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(switch.from, "original");
    assert_eq!(switch.to, "feature");
    assert_eq!(switch.base.unwrap().0, "main");
    assert!(
        ws.branch_switch(old.clone(), Some(end), initial.clone())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        ws.branch_switch(old.clone(), Some(old.clone()), initial)
            .await
            .unwrap()
            .is_none()
    );
    assert!(ws.branch_switch(old, None, None).await.unwrap().is_none());
}
