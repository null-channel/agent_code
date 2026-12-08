//! Results that list more entries than fit in one message: cut short with
//! the protocol's `truncated` flag where it has one, otherwise refused with
//! `invalid_params` asking the caller to narrow the request (never an
//! internal error).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_protocol::ErrorCode;
use ac_protocol::TurnId;
use ac_protocol::framing::MAX_MESSAGE_BYTES;
use ac_protocol::methods::{
    FileChange, FileDiff, FsEntry, FsEntryKind, FsListResult, FsMatch, FsSearchKind,
    FsSearchResult, WorkspaceCapabilities,
};
use ac_protocol::model::CheckpointPosition;
use ac_server::testing::TestServer;
use ac_server::{WorkspaceCtx, WorkspaceError, WorkspaceService};
use async_trait::async_trait;
use common::*;
use serde_json::json;

/// Enough entries of this length to pass the frame limit several times
/// over.
const COUNT: usize = 100_000;

fn long(n: usize) -> String {
    format!("{n:06}-{}", "x".repeat(200))
}

/// A workspace whose directories, searches and diffs are enormous.
struct Huge;

#[async_trait]
impl WorkspaceService for Huge {
    fn capabilities(&self) -> WorkspaceCapabilities {
        WorkspaceCapabilities {
            push: false,
            checkpoints: true,
            worktrees: false,
        }
    }

    async fn checkpoint(
        &self,
        _ctx: &WorkspaceCtx,
        _turn_id: &TurnId,
        _position: CheckpointPosition,
    ) -> Result<Option<String>, WorkspaceError> {
        Ok(Some("cp".into()))
    }

    async fn diff(
        &self,
        _ctx: &WorkspaceCtx,
        _from: &str,
        _to: Option<&str>,
        paths: Option<&[String]>,
    ) -> Result<Vec<FileDiff>, WorkspaceError> {
        let n = if paths.is_some() { 3 } else { COUNT };
        Ok((0..n)
            .map(|i| FileDiff {
                path: long(i),
                old_path: None,
                change: FileChange::Modified,
                unified: String::new(),
                added: 1,
                removed: 1,
                binary: false,
            })
            .collect())
    }

    async fn list(&self, _ctx: &WorkspaceCtx, path: &str) -> Result<FsListResult, WorkspaceError> {
        let n = if path.is_empty() { COUNT } else { 3 };
        Ok(FsListResult {
            entries: (0..n)
                .map(|i| FsEntry {
                    name: long(i),
                    path: long(i),
                    kind: FsEntryKind::File,
                    size: Some(1),
                })
                .collect(),
        })
    }

    async fn search(
        &self,
        _ctx: &WorkspaceCtx,
        _query: &str,
        _kind: &FsSearchKind,
        _limit: Option<u32>,
    ) -> Result<FsSearchResult, WorkspaceError> {
        Ok(FsSearchResult {
            matches: (0..COUNT)
                .map(|i| FsMatch {
                    path: long(i),
                    line: Some(1),
                    text: Some(long(i)),
                })
                .collect(),
            truncated: false,
        })
    }
}

fn code(e: &ac_server::testing::TestError) -> (ErrorCode, Option<String>) {
    let e = e.rpc().expect("an rpc error");
    (e.code, e.data.as_ref().and_then(|d| d.field.clone()))
}

#[tokio::test(start_paused = true)]
async fn oversized_listings_are_cut_short_or_refused_clearly() {
    let ts = TestServer::builder()
        .workspace(Arc::new(Huge))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let s = create(&ts, &mut c, "mock").await;
    subscribe(&mut c, &s.id, None).await;
    run_turn(&mut c, &s.id, "hello").await;

    // fs/search has `truncated`: the leading matches, flagged.
    let r = c
        .request(
            "fs/search",
            json!({"session_id": s.id, "query": "x", "kind": "content"}),
        )
        .await
        .unwrap();
    assert_eq!(r["truncated"], true);
    let kept = r["matches"].as_array().unwrap();
    assert!(!kept.is_empty() && kept.len() < COUNT);
    assert_eq!(kept[0]["path"], long(0));
    assert!(serde_json::to_vec(&r).unwrap().len() < MAX_MESSAGE_BYTES);

    // fs/list has no such flag: narrow the request.
    let e = c
        .request("fs/list", json!({"session_id": s.id, "path": ""}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), (ErrorCode::INVALID_PARAMS, Some("path".into())));
    let ok = c
        .request("fs/list", json!({"session_id": s.id, "path": "sub"}))
        .await
        .unwrap();
    assert_eq!(ok["entries"].as_array().unwrap().len(), 3);

    // workspace/diff neither: narrow it with `paths`.
    let e = c
        .request("workspace/diff", json!({"session_id": s.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), (ErrorCode::INVALID_PARAMS, Some("paths".into())));
    let ok = c
        .request(
            "workspace/diff",
            json!({"session_id": s.id, "paths": [long(0)]}),
        )
        .await
        .unwrap();
    assert_eq!(ok["files"].as_array().unwrap().len(), 3);
}
