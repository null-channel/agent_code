//! Helpers for the project trust tests: temporary project roots with
//! `.agentcode/` files, a driver that records what it was opened with, and
//! short typed calls.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ac_driver_api::protocol::{DriverProbeParams, OpenParams, ProbeReport};
use ac_driver_api::{Driver, DriverHost, DriverSession, EventSender, MockDriver};
use ac_protocol::driver::{DriverDescriptor, DriverError};
use ac_protocol::methods::{
    AgentList, AgentListParams, ProjectAdd, ProjectAddParams, ProjectConfig, ProjectConfigParams,
    ProjectConfigResult, ProjectTrust, ProjectTrustParams, SessionCreate, SessionCreateParams,
};
use ac_protocol::model::{AgentInfo, Project, Session};
use ac_protocol::{AgentId, ProjectId};
use ac_server::testing::{TestClient, TestError};
use async_trait::async_trait;

/// A project root in a temporary directory.
pub struct Root {
    pub dir: tempfile::TempDir,
}

impl Root {
    pub fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    pub fn root(&self) -> String {
        self.path().to_string_lossy().into_owned()
    }

    /// Writes a file under the root, making directories.
    pub fn write(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p
    }

    pub fn config(&self, text: &str) -> PathBuf {
        self.write(".agentcode/config.toml", text)
    }

    pub fn agent(&self, id: &str, text: &str) -> PathBuf {
        self.write(&format!(".agentcode/agents/{id}.md"), text)
    }
}

/// An agent file on the mock driver with a name and a prompt.
pub fn mock_agent_file(name: &str) -> String {
    format!(
        "---\ndriver: mock\nname: {name}\ndescription: A project agent.\n---\nYou are {name}.\n"
    )
}

pub async fn add(c: &mut TestClient, root: &str) -> Project {
    c.call::<ProjectAdd>(ProjectAddParams {
        machine_id: None,
        root: root.to_owned(),
        name: None,
        idempotency_key: None,
    })
    .await
    .unwrap()
    .project
}

pub async fn trust(
    c: &mut TestClient,
    id: &ProjectId,
    trusted: bool,
) -> Result<Project, TestError> {
    trust_previewed(c, id, trusted, None).await
}

/// `project/trust` with the digest of a preview.
pub async fn trust_previewed(
    c: &mut TestClient,
    id: &ProjectId,
    trusted: bool,
    digest: Option<String>,
) -> Result<Project, TestError> {
    c.call::<ProjectTrust>(ProjectTrustParams {
        project_id: id.clone(),
        trusted,
        digest,
        idempotency_key: None,
    })
    .await
    .map(|r| r.project)
}

pub async fn preview(c: &mut TestClient, id: &ProjectId) -> ProjectConfigResult {
    c.call::<ProjectConfig>(ProjectConfigParams {
        project_id: id.clone(),
    })
    .await
    .unwrap()
}

pub async fn agents(c: &mut TestClient, project: Option<&ProjectId>) -> Vec<AgentInfo> {
    c.call::<AgentList>(AgentListParams {
        machine_id: None,
        project_id: project.cloned(),
    })
    .await
    .unwrap()
    .agents
}

pub fn ids(agents: &[AgentInfo]) -> Vec<&str> {
    agents.iter().map(|a| a.id.as_str()).collect()
}

pub async fn create_in(
    c: &mut TestClient,
    project: &ProjectId,
    agent: &str,
) -> Result<Session, TestError> {
    c.call::<SessionCreate>(SessionCreateParams {
        project_id: project.clone(),
        agent_id: AgentId::from(agent),
        workspace: None,
        config: None,
        title: None,
        idempotency_key: None,
    })
    .await
    .map(|r| r.session)
}

/// The message of an RPC error.
pub fn message(e: &TestError) -> String {
    e.rpc().expect("an rpc error").message.clone()
}

/// A mock driver that records the params of every `open`.
pub struct Recorder {
    inner: MockDriver,
    kind: String,
    pub opens: Mutex<Vec<OpenParams>>,
    pub probes: Mutex<Vec<DriverProbeParams>>,
}

impl Recorder {
    pub fn new(kind: &str) -> Arc<Self> {
        Arc::new(Self {
            inner: MockDriver::new(),
            kind: kind.to_owned(),
            opens: Mutex::new(Vec::new()),
            probes: Mutex::new(Vec::new()),
        })
    }

    pub fn opened(&self) -> Vec<OpenParams> {
        self.opens.lock().unwrap().clone()
    }

    pub fn probed(&self) -> Vec<DriverProbeParams> {
        self.probes.lock().unwrap().clone()
    }
}

#[async_trait]
impl Driver for Recorder {
    fn descriptor(&self) -> DriverDescriptor {
        let mut d = self.inner.descriptor();
        d.kind = self.kind.as_str().into();
        d
    }

    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        self.probes.lock().unwrap().push(params.clone());
        self.inner.probe(params).await
    }

    async fn open(
        &self,
        params: OpenParams,
        host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        self.opens.lock().unwrap().push(params.clone());
        self.inner.open(params, host, events).await
    }
}

/// Symlinks `link` to `target`.
pub fn symlink(target: &Path, link: &Path) {
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, link).unwrap();
}
