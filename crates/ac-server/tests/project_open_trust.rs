//! What a driver is told about its project's trust, withdrawing trust while
//! a session on the project's agent is being created, and the scope a
//! probe of a project's own agent needs.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "common/project.rs"]
mod project;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ac_driver_api::protocol::{DriverProbeParams, OpenParams, ProbeReport};
use ac_driver_api::{Driver, DriverHost, DriverSession, EventSender, MockDriver};
use ac_protocol::driver::{DriverDescriptor, DriverError};
use ac_protocol::methods::{AgentProbe, AgentProbeParams, AuthTokenCreate, AuthTokenCreateParams};
use ac_protocol::model::{
    Capabilities, ConfigEffect, ConfigValue, ContentBlock, Resolution, Scope,
};
use ac_protocol::{AgentId, ErrorCode};
use ac_server::PeerInfo;
use ac_server::config::AgentDefinition;
use ac_server::testing::{TestClient, TestServer};
use async_trait::async_trait;
use project::*;
use tokio::sync::Notify;

#[tokio::test(start_paused = true)]
async fn every_open_says_whether_the_project_is_trusted_now() {
    let root = Root::new();
    let rec = Recorder::new("rec");
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(AgentDefinition::new("u", "rec", "User agent"))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;

    create_in(&mut c, &p.id, "u").await.unwrap();
    trust(&mut c, &p.id, true).await.unwrap();
    create_in(&mut c, &p.id, "u").await.unwrap();
    trust(&mut c, &p.id, false).await.unwrap();
    create_in(&mut c, &p.id, "u").await.unwrap();
    let flags: Vec<bool> = rec.opened().iter().map(|o| o.project_trusted).collect();
    assert_eq!(flags, vec![false, true, false]);
}

/// A driver whose `open` waits until released, counting sessions closed.
struct Gate {
    inner: MockDriver,
    entered: Notify,
    release: Notify,
    closed: Arc<AtomicUsize>,
}

struct Counted {
    inner: Box<dyn DriverSession>,
    closed: Arc<AtomicUsize>,
}

#[async_trait]
impl DriverSession for Counted {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }
    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.inner.start_turn(input).await
    }
    async fn interrupt(&mut self) -> Result<(), DriverError> {
        self.inner.interrupt().await
    }
    async fn resolve_request(
        &mut self,
        id: &str,
        resolution: Resolution,
    ) -> Result<(), DriverError> {
        self.inner.resolve_request(id, resolution).await
    }
    async fn set_config(
        &mut self,
        key: &str,
        value: ConfigValue,
    ) -> Result<ConfigEffect, DriverError> {
        self.inner.set_config(key, value).await
    }
    async fn close(self: Box<Self>) -> Result<(), DriverError> {
        self.closed.fetch_add(1, Ordering::SeqCst);
        self.inner.close().await
    }
}

#[async_trait]
impl Driver for Gate {
    fn descriptor(&self) -> DriverDescriptor {
        let mut d = self.inner.descriptor();
        d.kind = "gate".into();
        d
    }

    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        self.inner.probe(params).await
    }

    async fn open(
        &self,
        params: OpenParams,
        host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        self.entered.notify_one();
        self.release.notified().await;
        let inner = self.inner.open(params, host, events).await?;
        Ok(Box::new(Counted {
            inner,
            closed: self.closed.clone(),
        }))
    }
}

#[tokio::test(start_paused = true)]
async fn withdrawing_trust_during_a_create_closes_the_new_driver_session() {
    let root = Root::new();
    root.agent(
        "helper",
        "---\ndriver: gate\nname: Helper\ndescription: A project agent.\n---\nHi.\n",
    );
    let gate = Arc::new(Gate {
        inner: MockDriver::new(),
        entered: Notify::new(),
        release: Notify::new(),
        closed: Arc::new(AtomicUsize::new(0)),
    });
    let ts = TestServer::builder()
        .driver("gate", gate.clone())
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();

    let mut other = ts.client().await.unwrap();
    let pid = p.id.clone();
    let creating = tokio::spawn(async move { create_in(&mut other, &pid, "helper").await });
    gate.entered.notified().await;
    trust(&mut c, &p.id, false).await.unwrap();
    gate.release.notify_one();

    let err = creating.await.unwrap().unwrap_err();
    assert_eq!(err.rpc().unwrap().code, ErrorCode::INVALID_STATE);
    assert!(message(&err).contains("not trusted"), "{}", message(&err));
    assert_eq!(gate.closed.load(Ordering::SeqCst), 1);
}

async fn token_client(ts: &TestServer, admin: &mut TestClient, scopes: Vec<Scope>) -> TestClient {
    let secret = admin
        .call::<AuthTokenCreate>(AuthTokenCreateParams {
            name: "t".into(),
            scopes,
            expires_at: None,
            idempotency_key: None,
        })
        .await
        .unwrap()
        .secret;
    let mut c = ts.raw_client(PeerInfo::network(None));
    c.initialize(Some(&secret)).await.unwrap();
    c
}

async fn probe(
    c: &mut TestClient,
    agent: &str,
    project: &ac_protocol::ProjectId,
) -> Result<(), ac_server::testing::TestError> {
    c.call::<AgentProbe>(AgentProbeParams {
        machine_id: None,
        agent_id: AgentId::from(agent),
        project_id: Some(project.clone()),
    })
    .await
    .map(|_| ())
}

#[tokio::test(start_paused = true)]
async fn probing_a_projects_own_agent_needs_the_operate_scope() {
    let root = Root::new();
    root.agent("helper", &mock_agent_file("Helper"));
    let ts = TestServer::start().await.unwrap();
    let mut admin = ts.client().await.unwrap();
    let p = add(&mut admin, &root.root()).await;
    trust(&mut admin, &p.id, true).await.unwrap();

    let mut read = token_client(&ts, &mut admin, vec![Scope::Read]).await;
    let err = probe(&mut read, "helper", &p.id).await.unwrap_err();
    let rpc = err.rpc().unwrap();
    assert_eq!(rpc.code, ErrorCode::FORBIDDEN);
    assert_eq!(
        rpc.data.clone().unwrap().required_scope,
        Some(Scope::Operate)
    );
    // The server's own agents need `read` only, with or without a project.
    probe(&mut read, "mock", &p.id).await.unwrap();

    let mut op = token_client(&ts, &mut admin, vec![Scope::Read, Scope::Operate]).await;
    probe(&mut op, "helper", &p.id).await.unwrap();
}

/// A session on a server agent opened while the project was trusted (its
/// harness may have loaded the project's own hooks or MCP servers) runs
/// its next turn on a driver session opened without trust once trust is
/// withdrawn.
#[tokio::test(start_paused = true)]
async fn withdrawing_trust_reopens_a_driver_opened_with_it() {
    let root = Root::new();
    let rec = Recorder::new("rec");
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(AgentDefinition::new("u", "rec", "User agent"))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;
    trust(&mut c, &p.id, true).await.unwrap();
    let s = create_in(&mut c, &p.id, "u").await.unwrap();
    common::subscribe(&mut c, &s.id, None).await;
    common::run_turn(&mut c, &s.id, "one").await;
    trust(&mut c, &p.id, false).await.unwrap();
    common::run_turn(&mut c, &s.id, "two").await;
    common::run_turn(&mut c, &s.id, "three").await;
    let flags: Vec<bool> = rec.opened().iter().map(|o| o.project_trusted).collect();
    assert_eq!(flags, vec![true, false]);
}
