//! Shared fixtures.

#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::sync::Arc;

use ac_llm::Catalog;
use ac_protocol::methods::usage::{UsagePurpose, UsageRow};
use ac_protocol::model::{InPlaceWorkspace, Project, Session, SessionStatus, Usage, Workspace};
use ac_protocol::{ProjectId, SessionId, Timestamp, TurnId};
use ac_store::{SessionBatch, Store};
use ac_usage::{CostEstimator, RowContext};

/// A catalog with known prices, independent of the bundled one.
pub const TEST_CATALOG: &str = r#"{
  "schema": 1,
  "as_of": "2026-11-29",
  "models": {
    "anthropic/claude-test-1": {
      "context_window": 200000, "max_output_tokens": 8000,
      "price": {"input": 3, "output": 15, "cache_read": 0.3, "cache_write": 3.75},
      "as_of": "2026-11-29"
    },
    "openai/gpt-test": {
      "context_window": 400000, "max_output_tokens": 8000,
      "price": {"input": 1, "output": 4, "cache_read": 0.1},
      "as_of": "2026-11-29"
    },
    "vendor-a/shared-model": {
      "context_window": 1000, "max_output_tokens": 100,
      "price": {"input": 1, "output": 1},
      "as_of": "2026-11-29"
    },
    "vendor-b/shared-model": {
      "context_window": 1000, "max_output_tokens": 100,
      "price": {"input": 2, "output": 2},
      "as_of": "2026-11-29"
    },
    "anthropic/no-price": {
      "context_window": 1000, "max_output_tokens": 100,
      "price": null,
      "as_of": "2026-11-29"
    }
  }
}"#;

pub fn estimator() -> CostEstimator {
    CostEstimator::new(Arc::new(Catalog::from_json(TEST_CATALOG).unwrap()))
}

pub fn usage(v: serde_json::Value) -> Usage {
    serde_json::from_value(v).unwrap()
}

pub fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap()
}

pub fn context(session: &Session, started_ms: i64) -> RowContext {
    RowContext {
        turn_id: Some(TurnId::generate()),
        session_id: session.id.clone(),
        project_id: session.project_id.clone(),
        agent_id: session.agent_id.clone(),
        driver: "mock".into(),
        purpose: UsagePurpose::Turn,
        started_at: ts(started_ms),
    }
}

pub fn project() -> Project {
    let id = ProjectId::generate();
    Project {
        root: format!("/home/me/{id}"),
        id,
        name: "app".into(),
        git: true,
        created_at: ts(1_000),
        trusted: false,
        local_config: false,
        // P1: a test project starts unarchived and unplaced.
        archived: false,
        position: None,
    }
}

pub fn session(project: &ProjectId, agent: &str) -> Session {
    Session {
        id: SessionId::generate(),
        project_id: project.clone(),
        agent_id: agent.into(),
        title: Some("A session".into()),
        status: SessionStatus::Idle,
        archived: false,
        workspace: Workspace::InPlace(InPlaceWorkspace {
            path: "/home/me/app".into(),
        }),
        config: Default::default(),
        capabilities: Default::default(),
        usage: Usage::default(),
        last_seq: 0,
        error: None,
        rate_limit: None,
        forked_from: None,
        created_at: ts(1_000),
        updated_at: ts(1_000),
    }
}

/// A project and a session for `agent` in it, committed.
pub async fn setup(store: &Store, agent: &str) -> Session {
    let p = project();
    store.insert_project(p.clone()).await.unwrap();
    let s = session(&p.id, agent);
    store.commit(SessionBatch::create(s.clone())).await.unwrap();
    s
}

/// Commits usage rows for `session`.
pub async fn insert(store: &Store, session: &Session, rows: Vec<UsageRow>) {
    let mut b = SessionBatch::new(session.id.clone());
    for r in rows {
        b.insert_usage(r);
    }
    store.commit(b).await.unwrap();
}
