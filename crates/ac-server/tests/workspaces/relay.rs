//! The relay: machines, merged lists, routing, order, one hop, scope.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;

use crate::relay_support::*;
use ac_protocol::events::EventPayload;
use ac_protocol::methods::{AuthTokenCreate, AuthTokenCreateParams};
use ac_protocol::model::{MachineStatus, Scope};
use ac_protocol::{MachineId, SessionId};
use ac_server::PeerInfo;
use ac_server::testing::MemoryMachines;
use serde_json::json;

#[tokio::test(start_paused = true)]
async fn a_machine_connects_and_its_projects_are_listed_with_it() {
    let t = two().await;
    let mut c = t.near.raw_client(PeerInfo::trusted_local());
    let init = c.initialize(None).await.unwrap();
    assert!(init.capabilities.machines);
    let v = c.request("machine/list", json!({})).await.unwrap();
    let m = &v["machines"][0];
    assert_eq!(m["id"], json!(t.mid));
    assert_eq!(m["status"], "connected");
    assert_eq!(m["name"], HOST);
    assert_eq!(m["server"]["id"], json!(t.far.server.config().identity.id));
    assert!(m.get("detail").is_none());

    let ps = projects(&mut c).await;
    assert_eq!(ps.len(), 2);
    let near = ps.iter().find(|p| p.id == t.near.project.id).unwrap();
    let far = ps.iter().find(|p| p.id == t.far.project.id).unwrap();
    assert_eq!(near.machine_id, None);
    assert_eq!(far.machine_id.as_ref(), Some(&t.mid));
    assert_eq!(far.root, "/srv/far-app");
    let mut positions: Vec<u32> = ps.iter().map(|p| p.position.unwrap()).collect();
    positions.sort_unstable();
    assert_eq!(positions, [0, 1]);
}

#[tokio::test(start_paused = true)]
async fn session_list_pages_through_this_server_then_each_machine() {
    let t = two().await;
    let mut c = t.near.client().await.unwrap();
    let mut f = t.far.client().await.unwrap();
    let mut want = HashSet::new();
    for _ in 0..2 {
        want.insert(create_in(&mut c, &t.near.project).await.id);
    }
    for _ in 0..3 {
        want.insert(create_in(&mut f, &t.far.project).await.id);
    }
    let got = all_sessions(&mut c, json!({"limit": 2})).await;
    assert_eq!(got.len(), 5, "{got:?}");
    assert_eq!(got.iter().cloned().collect::<HashSet<_>>(), want);

    // With a relayed project, the machine answers.
    let far_only = all_sessions(&mut c, json!({"project_id": t.far.project.id})).await;
    assert_eq!(far_only.len(), 3);
    let near_only = all_sessions(&mut c, json!({"project_id": t.near.project.id})).await;
    assert_eq!(near_only.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_session_is_created_on_the_far_server_through_the_near_one() {
    let t = two().await;
    let mut c = t.near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let s = create_in(&mut c, &far_project(&t)).await;
    assert_eq!(s.project_id, t.far.project.id);
    let created = c
        .events_until(
            |e| matches!(&e.payload, EventPayload::SessionCreated(d) if d.session.id == s.id),
        )
        .await
        .unwrap();
    assert!(!created.is_empty());
    // It is the far server's session.
    let mut f = t.far.client().await.unwrap();
    let got = f
        .request("session/get", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert_eq!(got["session"]["id"], json!(s.id));
    // And the near server's own store does not have it.
    let mine = t.near.server.store().session(s.id.clone()).await.unwrap();
    assert!(mine.is_none());
    // Getting it through the near server works.
    let got = c
        .request("session/get", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert_eq!(got["session"]["project_id"], json!(t.far.project.id));
}

#[tokio::test(start_paused = true)]
async fn a_session_this_server_has_not_seen_is_found_on_a_machine() {
    let t = two().await;
    let mut f = t.far.client().await.unwrap();
    let s = create_in(&mut f, &t.far.project).await;
    // The near server learns of it from the far feed; make sure the lookup
    // also works for an id it never listed by asking before that.
    let mut c = t.near.client().await.unwrap();
    let got = c
        .request("session/get", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert_eq!(got["session"]["id"], json!(s.id));
    let missing = SessionId::generate();
    let e = c
        .request("session/get", json!({"session_id": missing}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), -32003);
}

#[tokio::test(start_paused = true)]
async fn turns_requests_and_diffs_are_routed() {
    let t = two().await;
    let mut c = t.near.client().await.unwrap();
    let s = create_in(&mut c, &far_project(&t)).await;
    let sub = c
        .request("session/subscribe", json!({"session_id": s.id}))
        .await
        .unwrap();
    assert_eq!(sub["mode"], "snapshot");
    c.request(
        "turn/start",
        json!({"session_id": s.id, "input": [{"type": "text", "text": "script: permission"}]}),
    )
    .await
    .unwrap();
    let opened = c.until("request.opened").await.unwrap();
    let EventPayload::RequestOpened(r) = &opened.last().unwrap().payload else {
        panic!("expected request.opened")
    };
    let option =
        serde_json::to_value(&r.request).unwrap()["permission"]["options"][0]["id"].clone();
    let resolved = c
        .request(
            "request/respond",
            json!({"session_id": s.id, "request_id": r.request.id,
                   "resolution": {"type": "option", "option_id": option}}),
        )
        .await
        .unwrap();
    assert_eq!(resolved["request"]["status"], "resolved");
    c.until("turn.completed").await.unwrap();

    // `workspace/diff` answers as the far server does.
    let params = json!({"session_id": s.id});
    let near = c.request("workspace/diff", params.clone()).await;
    let mut f = t.far.client().await.unwrap();
    let far = f.request("workspace/diff", params).await;
    match (near, far) {
        (Ok(a), Ok(b)) => assert_eq!(a, b),
        (Err(a), Err(b)) => assert_eq!(code(&a), code(&b)),
        (a, b) => panic!("near {a:?}, far {b:?}"),
    }
}

async fn token(near: &ac_server::testing::TestServer, scopes: Vec<Scope>) -> String {
    let mut admin = near.client().await.unwrap();
    admin
        .call::<AuthTokenCreate>(AuthTokenCreateParams {
            name: "laptop".into(),
            scopes,
            expires_at: None,
            idempotency_key: None,
        })
        .await
        .unwrap()
        .secret
}

/// The machine sees the near server's scopes, so what its handler would
/// refuse a read-only caller is refused on the near server.
#[tokio::test(start_paused = true)]
async fn a_read_only_connection_cannot_probe_in_a_project_on_a_machine() {
    let t = two().await;
    let p = far_project(&t);
    let secret = token(&t.near, vec![Scope::Read]).await;
    let mut ro = t.near.raw_client(PeerInfo::network(None));
    ro.initialize(Some(&secret)).await.unwrap();
    let err = ro
        .request(
            "agent/probe",
            json!({"agent_id": "mock", "project_id": p.id}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&err), ac_protocol::ErrorCode::FORBIDDEN.0);
    assert_eq!(
        err.rpc().unwrap().data.clone().unwrap().required_scope,
        Some(Scope::Operate)
    );
    // The machine's own agents, asked for without a project, need `read`.
    ro.request(
        "agent/probe",
        json!({"agent_id": "mock", "machine_id": t.mid}),
    )
    .await
    .unwrap();

    let secret = token(&t.near, vec![Scope::Read, Scope::Operate]).await;
    let mut op = t.near.raw_client(PeerInfo::network(None));
    op.initialize(Some(&secret)).await.unwrap();
    op.request(
        "agent/probe",
        json!({"agent_id": "mock", "project_id": p.id}),
    )
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_read_only_connection_cannot_start_a_turn_on_a_machine() {
    let t = two().await;
    let mut admin = t.near.client().await.unwrap();
    let s = create_in(&mut admin, &far_project(&t)).await;
    let secret = token(&t.near, vec![Scope::Read]).await;
    let mut ro = t.near.raw_client(PeerInfo::network(None));
    ro.initialize(Some(&secret)).await.unwrap();
    // Reading is fine.
    ro.request("session/get", json!({"session_id": s.id}))
        .await
        .unwrap();
    let e = ro
        .request(
            "turn/start",
            json!({"session_id": s.id, "input": [{"type": "text", "text": "hi"}]}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), -32002);
    // Nor add a machine (admin).
    let e = ro
        .request("machine/add", json!({"ssh": {"host": "other"}}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), -32002);
}

#[tokio::test(start_paused = true)]
async fn machine_add_checks_what_ssh_will_be_given() {
    let t = two().await;
    let mut c = t.near.client().await.unwrap();
    for host in ["", "-oProxyCommand=sh", "far away", "far\nx"] {
        let e = c
            .request("machine/add", json!({"ssh": {"host": host}}))
            .await
            .unwrap_err();
        assert_eq!(code(&e), -32602, "{host:?}");
    }
    let e = c
        .request(
            "machine/add",
            json!({"ssh": {"host": "x", "command": "agentcode --evil"}}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), -32602);
    // The same host and command: the machine there is returned.
    let again = c
        .request(
            "machine/add",
            json!({"ssh": {"host": HOST, "command": "agentcode"}}),
        )
        .await
        .unwrap();
    assert_eq!(again["machine"]["id"], json!(t.mid));
    // A taken name.
    let e = c
        .request(
            "machine/add",
            json!({"name": HOST, "ssh": {"host": "elsewhere"}}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), -32004);
    let v = c.request("machine/list", json!({})).await.unwrap();
    assert_eq!(v["machines"].as_array().unwrap().len(), 1);
    // Unknown machines.
    let unknown = MachineId::generate();
    for m in ["machine/remove", "machine/connect"] {
        let e = c
            .request(m, json!({"machine_id": unknown}))
            .await
            .unwrap_err();
        assert_eq!(code(&e), -32003);
    }
    let e = c
        .request("agent/list", json!({"machine_id": unknown}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), -32003);
}

#[tokio::test(start_paused = true)]
async fn agent_list_with_a_machine_id_is_the_machines() {
    let t = two().await;
    let mut c = t.near.client().await.unwrap();
    let near = c.request("agent/list", json!({})).await.unwrap();
    let far = c
        .request("agent/list", json!({"machine_id": t.mid}))
        .await
        .unwrap();
    let mut f = t.far.client().await.unwrap();
    let direct = f.request("agent/list", json!({})).await.unwrap();
    assert_eq!(
        far["agents"].as_array().unwrap().len(),
        direct["agents"].as_array().unwrap().len()
    );
    assert!(near["agents"].is_array());
}

#[tokio::test(start_paused = true)]
async fn projects_are_reordered_across_machines() {
    let t = two().await;
    let mut c = t.near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let ids = [t.far.project.id.clone(), t.near.project.id.clone()];
    // First the other way round, so the second order moves both.
    c.request("project/reorder", json!({"project_ids": [ids[1], ids[0]]}))
        .await
        .unwrap();
    c.take_events();
    let r = c
        .request("project/reorder", json!({"project_ids": ids}))
        .await
        .unwrap();
    let got: Vec<String> = r["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(got, ids.iter().map(ToString::to_string).collect::<Vec<_>>());
    assert_eq!(r["projects"][0]["machine_id"], json!(t.mid));
    assert_eq!(r["projects"][0]["position"], 0);
    assert_eq!(r["projects"][1]["position"], 1);
    let listed = projects(&mut c).await;
    assert_eq!(listed[0].id, t.far.project.id);
    assert_eq!(listed[1].id, t.near.project.id);
    // The local store keeps the local project's place.
    let stored = t.near.server.store().projects().await.unwrap();
    assert_eq!(stored[0].position, Some(1));
    // Each move was announced.
    let events = c
        .events_until(|e| matches!(&e.payload, EventPayload::ProjectChanged(d) if d.project.id == t.near.project.id && d.project.position == Some(1)))
        .await
        .unwrap();
    assert!(!events.is_empty());
    // Unknown and repeated ids change nothing.
    for bad in [
        json!([ids[0], ids[0]]),
        json!([ac_protocol::ProjectId::generate()]),
    ] {
        let e = c
            .request("project/reorder", json!({"project_ids": bad}))
            .await
            .unwrap_err();
        assert_eq!(code(&e), -32602);
    }
}

#[tokio::test(start_paused = true)]
async fn a_machines_own_machines_are_left_out() {
    // far relays third; near relays far.
    let net = MemoryMachines::new();
    let third = third_server().await;
    net.serve("third", &third.server);
    let far = ac_server::testing::TestServer::builder()
        .project_root("/srv/far-app")
        .maintenance_off()
        .machine_connector(std::sync::Arc::new(net.clone()))
        .start()
        .await
        .unwrap();
    net.serve(HOST, &far.server);
    let mut fc = far.client().await.unwrap();
    fc.request("server/subscribe", json!({})).await.unwrap();
    let r = fc
        .request("machine/add", json!({"ssh": {"host": "third"}}))
        .await
        .unwrap();
    let third_id: MachineId = serde_json::from_value(r["machine"]["id"].clone()).unwrap();
    wait_status(&mut fc, &third_id, MachineStatus::Connected).await;
    let mut tc = third.client().await.unwrap();
    let hidden_session = create_in(&mut tc, &third.project).await;
    assert_eq!(projects(&mut fc).await.len(), 2);

    let near = near_server(&net, None).await;
    let mut c = near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let r = c
        .request("machine/add", json!({"ssh": {"host": HOST}}))
        .await
        .unwrap();
    let mid: MachineId = serde_json::from_value(r["machine"]["id"].clone()).unwrap();
    wait_status(&mut c, &mid, MachineStatus::Connected).await;
    let ps = projects(&mut c).await;
    let ids: HashSet<_> = ps.iter().map(|p| p.id.clone()).collect();
    assert_eq!(ps.len(), 2, "{ps:?}");
    assert!(ids.contains(&far.project.id));
    assert!(!ids.contains(&third.project.id));
    let sessions = all_sessions(&mut c, json!({})).await;
    assert!(!sessions.contains(&hidden_session.id));
    // Nor is it found by asking.
    let e = c
        .request("session/get", json!({"session_id": hidden_session.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), -32003);
}

async fn third_server() -> ac_server::testing::TestServer {
    ac_server::testing::TestServer::builder()
        .project_root("/srv/third-app")
        .maintenance_off()
        .start()
        .await
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn machines_survive_a_restart_but_what_they_showed_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    let net = MemoryMachines::new();
    let far = far_server().await;
    net.serve(HOST, &far.server);
    let mut f = far.client().await.unwrap();
    let far_session = create_in(&mut f, &far.project).await;

    let near = near_server(&net, Some(ac_store::Store::open(&path).await.unwrap())).await;
    let mut c = near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let r = c
        .request(
            "machine/add",
            json!({"name": "devbox", "ssh": {"host": HOST}}),
        )
        .await
        .unwrap();
    let mid: MachineId = serde_json::from_value(r["machine"]["id"].clone()).unwrap();
    wait_status(&mut c, &mid, MachineStatus::Connected).await;

    // The link drops and stays down: what the machine showed stays listed.
    net.set_down(HOST, true);
    net.cut(HOST);
    wait_status(&mut c, &mid, MachineStatus::Disconnected).await;
    let ps = projects(&mut c).await;
    assert!(ps.iter().any(|p| p.id == far.project.id));
    let sessions = all_sessions(&mut c, json!({})).await;
    assert!(sessions.contains(&far_session.id));
    let by_project = all_sessions(&mut c, json!({"project_id": far.project.id})).await;
    assert_eq!(by_project, vec![far_session.id.clone()]);
    let filtered = all_sessions(
        &mut c,
        json!({"project_id": far.project.id, "status": ["running"]}),
    )
    .await;
    assert!(filtered.is_empty());
    // Calls for it are unavailable meanwhile.
    let e = c
        .request("session/get", json!({"session_id": far_session.id}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), -32008);
    assert_eq!(
        e.rpc()
            .unwrap()
            .data
            .as_ref()
            .unwrap()
            .machine_id
            .as_deref(),
        Some(mid.as_str())
    );
    drop(c);
    drop(near);

    // Restarted with the machine still down: it is kept, its lists are not.
    let near = near_server(&net, Some(ac_store::Store::open(&path).await.unwrap())).await;
    let mut c = near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let v = c.request("machine/list", json!({})).await.unwrap();
    assert_eq!(v["machines"][0]["id"], json!(mid));
    assert_eq!(v["machines"][0]["name"], "devbox");
    let ps = projects(&mut c).await;
    assert!(!ps.iter().any(|p| p.id == far.project.id));
    let sessions = all_sessions(&mut c, json!({})).await;
    assert!(!sessions.contains(&far_session.id));

    // Back up: connected again, and listed again.
    net.set_down(HOST, false);
    c.request("machine/connect", json!({"machine_id": mid}))
        .await
        .unwrap();
    wait_status(&mut c, &mid, MachineStatus::Connected).await;
    let ps = projects(&mut c).await;
    assert!(ps.iter().any(|p| p.id == far.project.id));
}

#[tokio::test(start_paused = true)]
async fn a_removed_machine_leaves_the_lists() {
    let t = two().await;
    let mut c = t.near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    c.request("machine/remove", json!({"machine_id": t.mid}))
        .await
        .unwrap();
    let removed = c
        .events_until(|e| matches!(&e.payload, EventPayload::MachineChanged(d) if d.removed))
        .await
        .unwrap();
    assert!(!removed.is_empty());
    assert_eq!(projects(&mut c).await.len(), 1);
    let v = c.request("machine/list", json!({})).await.unwrap();
    assert!(v["machines"].as_array().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn github_owners_require_operate_before_routing() {
    let t = two().await;
    let secret = token(&t.near, vec![Scope::Read]).await;
    let mut ro = t.near.raw_client(PeerInfo::network(None));
    ro.initialize(Some(&secret)).await.unwrap();
    for params in [json!({}), json!({"machine_id":t.mid})] {
        let err = ro
            .request("project/github_owners", params)
            .await
            .unwrap_err();
        assert_eq!(code(&err), ac_protocol::ErrorCode::FORBIDDEN.0);
    }
}
