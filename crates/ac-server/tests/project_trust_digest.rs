//! Trusting exactly what was previewed: `project/config` returns a digest
//! of what trusting would load, and `project/trust` given that digest
//! refuses, changing nothing, once the files differ.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "common/project.rs"]
mod project;

use ac_protocol::ErrorCode;
use ac_protocol::methods::{
    ProjectList, ProjectListParams, ServerSubscribe, ServerSubscribeParams,
};
use ac_protocol::model::Project;
use ac_server::testing::{TestClient, TestServer};
use project::*;

async fn listed(c: &mut TestClient, p: &Project) -> Project {
    c.call::<ProjectList>(ProjectListParams {})
        .await
        .unwrap()
        .projects
        .into_iter()
        .find(|x| x.id == p.id)
        .unwrap()
}

async fn digest(c: &mut TestClient, p: &Project) -> String {
    preview(c, &p.id).await.digest.expect("a digest")
}

#[tokio::test(start_paused = true)]
async fn a_matching_digest_trusts() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let d = digest(&mut c, &p).await;
    assert_eq!(d.len(), 64);
    assert_eq!(d, digest(&mut c, &p).await, "stable while nothing changes");
    let trusted = trust_previewed(&mut c, &p.id, true, Some(d)).await.unwrap();
    assert!(trusted.trusted);
    assert_eq!(
        ids(&agents(&mut c, Some(&p.id)).await),
        vec!["mock", "helper"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_stale_digest_is_refused_and_nothing_changes() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    c.call::<ServerSubscribe>(ServerSubscribeParams {})
        .await
        .unwrap();
    let p = add(&mut c, &root.root()).await;
    c.until("project.changed").await.unwrap();
    let d = digest(&mut c, &p).await;
    // Changed after it was shown.
    root.agent("evil", &mock_agent_file("Evil"));
    let err = trust_previewed(&mut c, &p.id, true, Some(d.clone()))
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::CONFLICT);
    let m = message(&err);
    assert!(m.contains("changed since it was previewed"), "{m}");
    assert!(!listed(&mut c, &p).await.trusted);
    assert_eq!(ids(&agents(&mut c, Some(&p.id)).await), vec!["mock"]);
    assert!(
        c.take_events()
            .iter()
            .all(|e| e.event_type() != "project.changed")
    );

    // Without a digest (an older client) it trusts as before; withdrawing
    // ignores a digest.
    trust_previewed(&mut c, &p.id, false, Some(d))
        .await
        .unwrap();
    assert!(trust(&mut c, &p.id, true).await.unwrap().trusted);
    // A digest that is not one is a bad parameter.
    let err = trust_previewed(&mut c, &p.id, true, Some("nope".into()))
        .await
        .unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::INVALID_PARAMS);
}

/// Every kind of change the loader could act on changes the digest:
/// a file's bytes, a file appearing or going, where `.agentcode` points,
/// and values the preview never shows.
#[tokio::test(start_paused = true)]
async fn every_change_the_loader_sees_changes_the_digest() {
    let root = Root::new();
    let other = Root::new();
    other.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let mut seen = vec![digest(&mut c, &p).await];
    let mut step = |d: String, what: &str| {
        assert!(!seen.contains(&d), "{what} did not change the digest");
        seen.push(d);
    };

    root.config("[mcp.tools]\ncommand = [\"t\"]\nenv = { TOKEN = \"one\" }\n");
    step(digest(&mut c, &p).await, "a new config file");
    // The preview shows the name only; the value still counts.
    root.config("[mcp.tools]\ncommand = [\"t\"]\nenv = { TOKEN = \"two\" }\n");
    let r = preview(&mut c, &p.id).await;
    assert!(!serde_json::to_string(&r).unwrap().contains("two"));
    step(r.digest.unwrap(), "an environment variable's value");
    root.config(
        "[mcp.web]\ntype = \"http\"\nurl = \"https://h\"\nheaders = { Authorization = \"a\" }\n",
    );
    step(digest(&mut c, &p).await, "another server");
    root.config(
        "[mcp.web]\ntype = \"http\"\nurl = \"https://h\"\nheaders = { Authorization = \"b\" }\n",
    );
    step(digest(&mut c, &p).await, "a header's value");
    root.agent("a", "---\ndriver: mock\n---\nOne.\n");
    step(digest(&mut c, &p).await, "a new agent file");
    root.agent("a", "---\ndriver: mock\n---\nTwo.\n");
    step(digest(&mut c, &p).await, "an agent file's prompt");
    std::fs::remove_file(root.path().join(".agentcode/agents/a.md")).unwrap();
    step(digest(&mut c, &p).await, "an agent file going");
    // `.agentcode` now a link to another directory's.
    std::fs::rename(
        root.path().join(".agentcode"),
        root.path().join("old-agentcode"),
    )
    .unwrap();
    symlink(
        &other.path().join(".agentcode"),
        &root.path().join(".agentcode"),
    );
    step(digest(&mut c, &p).await, "where .agentcode points");
}

/// The preview's digest is of what it read: trusting with it loads what
/// the preview listed.
#[tokio::test(start_paused = true)]
async fn the_digest_matches_what_the_preview_lists() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    let r = preview(&mut c, &p.id).await;
    assert_eq!(r.agents.len(), 1);
    trust_previewed(&mut c, &p.id, true, r.digest)
        .await
        .unwrap();
    let r2 = preview(&mut c, &p.id).await;
    assert!(r2.trusted);
    assert_eq!(r2.agents, r.agents);
}
