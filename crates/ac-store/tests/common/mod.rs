//! Shared fixtures for the integration tests. Every test runs against both a
//! file database and an in-memory one (see `both!`).

#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use ac_protocol::methods::usage::{UsagePurpose, UsageRow};
use ac_protocol::model::{
    AgentMessageItem, InPlaceWorkspace, Item, ItemBody, ItemStatus, Liveness, PermissionOption,
    PermissionOptionKind, PermissionPrompt, PermissionRequest, Project, Request, RequestBody,
    RequestStatus, Session, SessionStatus, StopReason, Turn, TurnStatus, Usage, Workspace,
};
use ac_protocol::{ItemId, ProjectId, RequestId, SessionId, Timestamp, TurnId};
use ac_store::{SessionBatch, Store};

/// A file-backed store in a fresh temporary directory. Keep the directory
/// alive for the test's duration.
pub async fn file_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("db/agentcode.db"))
        .await
        .unwrap();
    (dir, store)
}

/// Runs each listed `async fn(Store)` once against a file store and once
/// against an in-memory store.
#[macro_export]
macro_rules! both {
    ($($name:ident),* $(,)?) => {
        mod file {
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                async fn $name() {
                    let (_dir, store) = $crate::common::file_store().await;
                    super::$name(store).await;
                }
            )*
        }
        mod memory {
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                async fn $name() {
                    let store = ac_store::Store::open_in_memory().await.unwrap();
                    super::$name(store).await;
                }
            )*
        }
    };
}

pub fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap()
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
        archived: false,
        position: None,
        remote: None,
        machine_id: None,
    }
}

pub fn session(project: &ProjectId) -> Session {
    Session {
        id: SessionId::generate(),
        project_id: project.clone(),
        agent_id: "mock".into(),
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

/// A project and a session in it, committed.
pub async fn setup(store: &Store) -> (Project, Session) {
    let p = project();
    store.insert_project(p.clone()).await.unwrap();
    let s = session(&p.id);
    store.commit(SessionBatch::create(s.clone())).await.unwrap();
    (p, s)
}

pub fn turn(session: &SessionId, index: u32) -> Turn {
    Turn {
        id: TurnId::generate(),
        session_id: session.clone(),
        index,
        status: TurnStatus::Completed,
        stop_reason: Some(StopReason::EndTurn),
        model: Some("m1".into()),
        started_at: ts(10_000 + i64::from(index) * 1_000),
        completed_at: Some(ts(10_500 + i64::from(index) * 1_000)),
        usage: Usage::default(),
        checkpoint: None,
        error: None,
        rewound_at: None,
    }
}

pub fn message(turn: &TurnId, text: &str) -> Item {
    Item {
        id: ItemId::generate(),
        turn_id: turn.clone(),
        parent_id: None,
        status: ItemStatus::Completed,
        created_at: ts(20_000),
        completed_at: Some(ts(20_001)),
        body: ItemBody::AgentMessage(AgentMessageItem { text: text.into() }),
    }
}

pub fn permission(session: &SessionId, turn: &TurnId, status: RequestStatus) -> Request {
    Request {
        id: RequestId::generate(),
        session_id: session.clone(),
        turn_id: Some(turn.clone()),
        item_id: None,
        liveness: Liveness::Live,
        status,
        body: RequestBody::Permission(PermissionRequest {
            permission: PermissionPrompt {
                title: "Run it".into(),
                description: None,
                options: vec![PermissionOption {
                    id: "o1".into(),
                    label: "Allow once".into(),
                    kind: PermissionOptionKind::AllowOnce,
                }],
            },
        }),
        resolution: None,
        resolved_by: None,
        created_at: ts(15_000),
        resolved_at: None,
    }
}

pub fn usage_row(s: &Session, turn: Option<&TurnId>, started_ms: i64, usage: Usage) -> UsageRow {
    UsageRow {
        turn_id: turn.cloned(),
        session_id: s.id.clone(),
        project_id: s.project_id.clone(),
        agent_id: s.agent_id.clone(),
        driver: "mock".into(),
        model: Some("m1".into()),
        purpose: UsagePurpose::Turn,
        started_at: ts(started_ms),
        usage,
    }
}

/// Commits `turns` turns with `items_per_turn` messages of `text_len` bytes
/// each. Returns the turns and their items in creation order.
pub async fn fill(
    store: &Store,
    s: &Session,
    turns: u32,
    items_per_turn: usize,
    text_len: usize,
) -> (Vec<Turn>, Vec<Item>) {
    let mut all_turns = Vec::new();
    let mut all_items = Vec::new();
    for i in 0..turns {
        let t = turn(&s.id, i);
        let mut b = SessionBatch::new(s.id.clone());
        b.put_turn(t.clone());
        for j in 0..items_per_turn {
            let it = message(&t.id, &format!("{i}.{j} {}", "x".repeat(text_len)));
            b.put_item(it.clone());
            all_items.push(it);
        }
        store.commit(b).await.unwrap();
        all_turns.push(t);
    }
    (all_turns, all_items)
}
