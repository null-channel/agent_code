//! `workspace/status`, `workspace/push` and `workspace/pull_request`, with
//! `workspace.pushed` events, on a local bare `origin` and a script
//! standing in for `gh`.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

mod common;
mod git_common;

use ac_protocol::ErrorCode;
use ac_protocol::events::Event;
use ac_server::ServerConfig;
use ac_server::config::ArchiveAfterPush;
use ac_server::testing::TestClient;
use common::*;
use git_common::{Remote, stored};
use serde_json::{Value, json};

fn code(e: &ac_server::testing::TestError) -> ErrorCode {
    e.rpc().expect("an rpc error").code
}

fn data_of(e: &Event) -> Value {
    serde_json::to_value(e).unwrap()["data"].clone()
}

async fn status(c: &mut TestClient, sid: &ac_protocol::SessionId) -> Value {
    c.request("workspace/status", json!({"session_id": sid}))
        .await
        .unwrap()
}

/// The status with what a push would commit and send.
async fn detail(c: &mut TestClient, sid: &ac_protocol::SessionId) -> Value {
    c.request(
        "workspace/status",
        json!({"session_id": sid, "detail": true}),
    )
    .await
    .unwrap()
}

/// The last `workspace.pushed` the session has had.
async fn pushed(c: &mut TestClient) -> Value {
    let events = c.until("workspace.pushed").await.unwrap();
    data_of(events.last().unwrap())
}

#[tokio::test(start_paused = true)]
async fn status_and_push_in_place() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;

    let st = status(&mut c, &s.id).await;
    assert_eq!(st["git"], true);
    assert_eq!(st["branch"], "main");
    assert_eq!(st["published"], true);
    assert_eq!(
        (st["changed"].clone(), st["ahead"].clone()),
        (json!(0), json!(0))
    );
    assert_eq!(st.get("pull_requests"), None);

    // Nothing to commit or push: it says so.
    let p = c
        .request("workspace/push", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert_eq!(p, json!({"branch": "main", "pushed": false}));
    let ev = pushed(&mut c).await;
    assert_eq!(ev, json!({"branch": "main", "pushed": false}));

    // Changes: one commit with the session's title, pushed.
    r.repo.write("one.txt", "1\n");
    r.repo.write("dir/two.txt", "2\n");
    r.commit_elsewhere("far.txt");
    r.git_in(&r.repo.root, &["fetch", "-q", "origin"]);
    let st = status(&mut c, &s.id).await;
    assert_eq!(st["changed"], 2);
    assert_eq!(st["behind"], 1);
    // The remote has a commit the branch lacks: refused, as a conflict,
    // after the commit was made, and the event says why.
    let e = c
        .request("workspace/push", json!({"session_id": s.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::CONFLICT);
    let ev = pushed(&mut c).await;
    assert_eq!(ev["pushed"], false);
    assert!(ev["commit"].is_string());
    assert!(ev["error"].as_str().unwrap().contains("lacks"), "{ev}");
    assert_eq!(
        r.git_in(&r.repo.root, &["log", "-1", "--format=%s"]).trim(),
        "test"
    );
    assert!(!stored(&ts, &s.id).await.archived);
    // Brought in, then pushed: nothing left to commit, the commit goes.
    r.git_in(&r.repo.root, &["merge", "-q", "--no-edit", "origin/main"]);
    let p = c
        .request(
            "workspace/push",
            json!({"session_id": s.id, "message": "Merged"}),
        )
        .await
        .unwrap();
    assert_eq!(p["pushed"], true);
    assert_eq!(p.get("commit"), None);
    assert!(!stored(&ts, &s.id).await.archived);
    let head = r.git_in(&r.repo.root, &["rev-parse", "HEAD"]);
    assert_eq!(r.remote_head("main").unwrap(), head.trim());
    let st = status(&mut c, &s.id).await;
    assert_eq!(
        (st["changed"].clone(), st["ahead"].clone()),
        (json!(0), json!(0))
    );
}

#[tokio::test(start_paused = true)]
async fn the_status_lists_what_a_push_would_do_when_asked() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;

    // Clean and pushed: asked for, there is nothing to list.
    let st = detail(&mut c, &s.id).await;
    assert_eq!(st["unpushed"], 0);
    assert_eq!((st.get("files"), st.get("commits")), (None, None));

    r.repo.write("one.txt", "1\n");
    r.repo.write("dir/two.txt", "2\n");
    r.git_in(
        &r.repo.root,
        &["commit", "-q", "--allow-empty", "-m", "Made by hand"],
    );
    let made = r.git_in(&r.repo.root, &["rev-parse", "HEAD"]);

    // Not asked for: the counts only, as before.
    let st = status(&mut c, &s.id).await;
    assert_eq!(
        (st["changed"].clone(), st["ahead"].clone()),
        (json!(2), json!(1))
    );
    assert_eq!(
        (st.get("files"), st.get("commits"), st.get("unpushed")),
        (None, None, None)
    );

    let st = detail(&mut c, &s.id).await;
    assert_eq!(
        st["files"],
        json!([
            {"path": "dir/two.txt", "change": "added"},
            {"path": "one.txt", "change": "added"},
        ])
    );
    assert_eq!(st["unpushed"], 1);
    let commits = st["commits"].as_array().unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0]["id"], made.trim());
    assert_eq!(commits[0]["subject"], "Made by hand");
    assert!(commits[0]["author"].is_string() && commits[0]["at"].is_string());

    // The message written for the commit is the one it gets.
    let p = c
        .request(
            "workspace/push",
            json!({"session_id": s.id, "message": "Two files\n\nWritten in the dialog."}),
        )
        .await
        .unwrap();
    assert_eq!(p["pushed"], true);
    assert_eq!(
        r.git_in(&r.repo.root, &["log", "-1", "--format=%B"]).trim(),
        "Two files\n\nWritten in the dialog."
    );
    let st = detail(&mut c, &s.id).await;
    assert_eq!(st["unpushed"], 0);
    assert_eq!((st.get("files"), st.get("commits")), (None, None));
}

#[tokio::test(start_paused = true)]
async fn push_never_overlaps_a_turn() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    start(&mut c, &s.id, "script: interrupt").await;
    r.repo.write("during.txt", "x\n");
    let e = c
        .request("workspace/push", json!({"session_id": s.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::CONFLICT);
    c.request("turn/interrupt", json!({"session_id": s.id}))
        .await
        .unwrap();
    c.until("turn.completed").await.unwrap();
    assert_eq!(
        r.remote_head("main"),
        Some(
            r.git_in(&r.repo.root, &["rev-parse", "HEAD"])
                .trim()
                .to_owned()
        )
    );
    let p = c
        .request("workspace/push", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert_eq!(p["pushed"], true);
}

async fn worktree(
    ts: &ac_server::testing::TestServer,
    c: &mut TestClient,
) -> (ac_protocol::SessionId, std::path::PathBuf) {
    let s = c
        .request(
            "session/create",
            json!({
                "project_id": ts.project.id,
                "agent_id": "mock",
                "title": "Worktree work",
                "workspace": {"mode": "worktree", "branch": "agentcode/wt"},
            }),
        )
        .await
        .unwrap()["session"]
        .clone();
    let sid: ac_protocol::SessionId = serde_json::from_value(s["id"].clone()).unwrap();
    let path = std::path::PathBuf::from(s["workspace"]["path"].as_str().unwrap());
    (sid, path)
}

#[tokio::test(start_paused = true)]
async fn worktree_push_rebases_onto_fresh_main_without_publishing_the_session_branch() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let (sid, path) = worktree(&ts, &mut c).await;
    subscribe(&mut c, &sid, None).await;
    let local = r.repo.git(&["rev-parse", "HEAD"]);
    r.commit_elsewhere("far.txt");
    let base = r.remote_head("main").unwrap();
    std::fs::write(path.join("wt.txt"), "wt\n").unwrap();
    let st = status(&mut c, &sid).await;
    assert_eq!(st["branch"], "agentcode/wt");
    assert_eq!(st["published"], false);
    assert_eq!(st["changed"], 1);
    let push = json!({"session_id": sid});
    let p = c.request("workspace/push", push.clone()).await.unwrap();
    assert_eq!(p["branch"], "main");
    assert_eq!(p["pushed"], true);
    assert_eq!(pushed(&mut c).await, p);
    assert!(stored(&ts, &sid).await.archived);
    let commit = p["commit"].as_str().unwrap();
    assert_eq!(r.remote_head("main").unwrap(), commit);
    assert_eq!(r.remote_head("agentcode/wt"), None);
    assert_eq!(r.git_in(&path, &["rev-parse", "HEAD"]).trim(), commit);
    assert_eq!(r.git_in(&path, &["rev-parse", "HEAD^"]).trim(), base);
    assert_eq!(
        r.git_in(&path, &["branch", "--show-current"]).trim(),
        "agentcode/wt"
    );
    assert!(path.join("far.txt").exists());
    assert_eq!(r.repo.git(&["rev-parse", "HEAD"]), local);
    assert!(!r.repo.root.join("wt.txt").exists());
    assert_eq!(status(&mut c, &sid).await["unpushed"], 0);
    assert_eq!(
        c.request("workspace/push", push).await.unwrap(),
        json!({"branch":"main","pushed":false})
    );
}

#[tokio::test(start_paused = true)]
async fn worktree_rebase_conflict_preserves_the_commit_and_aborts() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let (sid, path) = worktree(&ts, &mut c).await;
    subscribe(&mut c, &sid, None).await;
    r.commit_elsewhere("wt.txt");
    let base = r.remote_head("main");
    std::fs::write(path.join("wt.txt"), "mine\n").unwrap();
    let e = c
        .request("workspace/push", json!({"session_id":sid}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::CONFLICT);
    let ev = pushed(&mut c).await;
    assert_eq!(ev["pushed"], false);
    assert_eq!(ev["branch"], "main");
    assert!(ev["error"].as_str().unwrap().contains("aborted"));
    assert_eq!(ev["commit"], r.git_in(&path, &["rev-parse", "HEAD"]).trim());
    assert_eq!(
        r.git_in(&path, &["branch", "--show-current"]).trim(),
        "agentcode/wt"
    );
    assert!(r.git_in(&path, &["status", "--porcelain"]).is_empty());
    assert_eq!(
        std::fs::read_to_string(path.join("wt.txt")).unwrap(),
        "mine\n"
    );
    assert_eq!(r.remote_head("main"), base);
    assert_eq!(r.remote_head("agentcode/wt"), None);
    assert!(!stored(&ts, &sid).await.archived);
    assert_eq!(detail(&mut c, &sid).await["commits"][0]["id"], ev["commit"]);
}

/// Makes the checkout's `origin` read as a GitHub repository while git
/// reaches the bare repository (`url.<bare>.insteadOf`), and returns a
/// `gh` script that finds or opens one pull request.
fn as_github(r: &Remote) -> std::path::PathBuf {
    let url = "https://github.com/me/app.git";
    r.git_in(&r.repo.root, &["remote", "set-url", "origin", url]);
    let key = format!("url.{}.insteadOf", r.bare.display());
    r.git_in(&r.repo.root, &["config", &key, url]);
    let log = r.base.join("gh.log");
    let open = r.base.join("pr-open");
    r.script(
        "gh",
        &format!(
            "echo \"$@\" >> {log}\n\
             case \"$1 $2\" in\n\
             'pr list') if [ -f {open} ]; then echo '[{{\"url\":\"https://github.com/me/app/pull/1\"}}]'; else echo '[]'; fi ;;\n\
             'pr create') touch {open}; echo 'https://github.com/me/app/pull/1' ;;\n\
             *) exit 1 ;;\n\
             esac",
            log = log.display(),
            open = open.display(),
        ),
    )
}

#[tokio::test(start_paused = true)]
async fn pull_requests_are_opened_and_found() {
    let r = Remote::new();
    let gh = as_github(&r);
    let ts = r.server(r.limits(Some(&gh))).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    // On the default branch: refused.
    let here = create(&ts, &mut c, "mock").await;
    let st = status(&mut c, &here.id).await;
    assert_eq!(st["remote"]["key"], "github.com/me/app");
    assert_eq!(st.get("pull_requests"), None);
    let e = c
        .request("workspace/pull_request", json!({"session_id": here.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::INVALID_STATE);
    // In a worktree: pushed, then opened; a second call finds it.
    let s = c
        .request(
            "session/create",
            json!({
                "project_id": ts.project.id,
                "agent_id": "mock",
                "title": "Feature",
                "workspace": {"mode": "worktree", "branch": "feature"},
            }),
        )
        .await
        .unwrap()["session"]
        .clone();
    let sid: ac_protocol::SessionId = serde_json::from_value(s["id"].clone()).unwrap();
    subscribe(&mut c, &sid, None).await;
    let path = s["workspace"]["path"].as_str().unwrap().to_owned();
    std::fs::write(std::path::Path::new(&path).join("f.txt"), "f\n").unwrap();
    assert_eq!(status(&mut c, &sid).await["pull_requests"], true);
    let pr = c
        .request(
            "workspace/pull_request",
            json!({"session_id": sid, "body": "Why", "draft": true}),
        )
        .await
        .unwrap();
    assert_eq!(
        pr,
        json!({"url": "https://github.com/me/app/pull/1", "created": true})
    );
    let ev = pushed(&mut c).await;
    assert_eq!(ev["branch"], "feature");
    assert_eq!(ev["pushed"], true);
    assert!(r.remote_head("feature").is_some());
    assert!(!stored(&ts, &sid).await.archived);
    let pr = c
        .request("workspace/pull_request", json!({"session_id": sid}))
        .await
        .unwrap();
    assert_eq!(pr["created"], false);
    ts.server.run_maintenance().await;
    assert!(!stored(&ts, &sid).await.archived);
    // The second PR lookup sent nothing, but it still names the pending tip.
    r.repo.git(&["push", "origin", "feature:main"]);
    ts.server.run_maintenance().await;
    assert!(stored(&ts, &sid).await.archived);
    let calls = std::fs::read_to_string(r.base.join("gh.log")).unwrap();
    assert!(
        calls.contains("pr create --repo me/app --head feature --title Feature --body Why --draft"),
        "{calls}"
    );
    // Without gh: unsupported.
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    let e = c
        .request("workspace/pull_request", json!({"session_id": s.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), ErrorCode::UNSUPPORTED);
}

#[tokio::test(start_paused = true)]
async fn commit_and_push_archives_once_with_normal_session_events() {
    let r = Remote::new();
    let ts = r.server(r.limits(None)).start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    c.request("server/subscribe", json!({})).await.unwrap();

    let push = json!({"session_id": s.id});
    c.request("workspace/push", push.clone()).await.unwrap();
    assert_eq!(pushed(&mut c).await["pushed"], false);
    assert!(!stored(&ts, &s.id).await.archived);

    r.repo.write("change.txt", "one");
    c.request("workspace/push", push.clone()).await.unwrap();
    let events = c.until("session.changed").await.unwrap();
    assert_eq!(
        types(&events),
        ["workspace.pushed", "session.updated", "session.changed"]
    );
    assert_gapless(&events);
    assert_eq!(data_of(&events[1])["archived"], true);
    assert_eq!(data_of(&events[2])["session"]["archived"], true);
    let saved = stored(&ts, &s.id).await;
    assert!(saved.archived);
    assert_eq!(events[1].seq, Some(saved.last_seq));

    // A further successful push must not emit a second archive patch.
    r.repo.write("change.txt", "two");
    c.request("workspace/push", push.clone()).await.unwrap();
    assert_eq!(pushed(&mut c).await["pushed"], true);
    assert_eq!(stored(&ts, &s.id).await.last_seq, saved.last_seq + 1);
    let restored = c
        .request(
            "session/update",
            json!({"session_id": s.id, "archived": false}),
        )
        .await
        .unwrap();
    assert_eq!(restored["session"]["archived"], false);
}

#[tokio::test(start_paused = true)]
async fn archive_policy_can_disable_or_include_existing_commits() {
    for rule in [ArchiveAfterPush::Never, ArchiveAfterPush::Manual] {
        let r = Remote::new();
        let mut config = ServerConfig::default();
        config.workflows.archive_after_push = rule;
        let ts = r
            .server(r.limits(None))
            .server_config(config)
            .start()
            .await
            .unwrap();
        let mut c = ts.client().await.unwrap();
        let s = create(&ts, &mut c, "mock").await;
        if rule == ArchiveAfterPush::Manual {
            r.git_in(
                &r.repo.root,
                &["commit", "-q", "--allow-empty", "-m", "done"],
            );
        } else {
            r.repo.write("change.txt", "one");
        }
        let push = c
            .request("workspace/push", json!({"session_id": s.id}))
            .await
            .unwrap();
        assert_eq!(push["pushed"], true);
        let saved = stored(&ts, &s.id).await;
        assert_eq!(saved.archived, rule == ArchiveAfterPush::Manual);
    }
}
