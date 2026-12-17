//! Two in-process servers, the near one relaying the far one through
//! [`MemoryMachines`].
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::sync::Arc;

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::model::{Machine, MachineStatus, Project, Session};
use ac_protocol::{MachineId, SessionId};
use ac_server::testing::{MemoryMachines, TestClient, TestError, TestServer};
use serde_json::{Value, json};

pub const HOST: &str = "far";

pub struct Two {
    pub far: TestServer,
    pub near: TestServer,
    pub net: MemoryMachines,
    pub mid: MachineId,
}

pub async fn far_server() -> TestServer {
    TestServer::builder()
        .project_root("/srv/far-app")
        .maintenance_off()
        .start()
        .await
        .unwrap()
}

pub async fn near_server(net: &MemoryMachines, store: Option<ac_store::Store>) -> TestServer {
    let mut b = TestServer::builder()
        .project_root("/srv/near-app")
        .maintenance_off()
        .machine_connector(Arc::new(net.clone()));
    if let Some(s) = store {
        b = b.store(s);
    }
    b.start().await.unwrap()
}

/// A near server relaying a far one, connected.
pub async fn two() -> Two {
    let net = MemoryMachines::new();
    let far = far_server().await;
    net.serve(HOST, &far.server);
    let near = near_server(&net, None).await;
    let mut c = near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let r = c
        .request("machine/add", json!({"ssh": {"host": HOST}}))
        .await
        .unwrap();
    let mid: MachineId = serde_json::from_value(r["machine"]["id"].clone()).unwrap();
    wait_status(&mut c, &mid, MachineStatus::Connected).await;
    Two {
        far,
        near,
        net,
        mid,
    }
}

/// Waits for `machine.changed` saying the machine has `status`.
pub async fn wait_status(c: &mut TestClient, mid: &MachineId, status: MachineStatus) -> Machine {
    let events = c
        .events_until(|e| match &e.payload {
            EventPayload::MachineChanged(d) => &d.machine.id == mid && d.machine.status == status,
            _ => false,
        })
        .await
        .unwrap();
    match &events.last().unwrap().payload {
        EventPayload::MachineChanged(d) => d.machine.clone(),
        _ => unreachable!(),
    }
}

pub async fn projects(c: &mut TestClient) -> Vec<Project> {
    let v = c.request("project/list", json!({})).await.unwrap();
    serde_json::from_value(v["projects"].clone()).unwrap()
}

/// Every page of `session/list` with `params`.
pub async fn all_sessions(c: &mut TestClient, params: Value) -> Vec<SessionId> {
    let mut out = Vec::new();
    let mut params = params;
    loop {
        let v = c.request("session/list", params.clone()).await.unwrap();
        for s in v["items"].as_array().unwrap() {
            out.push(serde_json::from_value(s["id"].clone()).unwrap());
        }
        match v["next_cursor"].as_str() {
            Some(cur) => params["cursor"] = json!(cur),
            None => return out,
        }
    }
}

/// A session made through `c` in `project`.
pub async fn create_in(c: &mut TestClient, project: &Project) -> Session {
    let v = c
        .request(
            "session/create",
            json!({"project_id": project.id, "agent_id": "mock", "title": "t"}),
        )
        .await
        .unwrap();
    serde_json::from_value(v["session"].clone()).unwrap()
}

pub fn far_project(t: &Two) -> Project {
    t.far.project.clone()
}

pub fn code(e: &TestError) -> i64 {
    e.rpc().expect("an rpc error").code.0
}

pub fn session_events<'a>(events: &'a [Event], sid: &SessionId) -> Vec<&'a Event> {
    events
        .iter()
        .filter(|e| e.session_id.as_ref() == Some(sid))
        .collect()
}
