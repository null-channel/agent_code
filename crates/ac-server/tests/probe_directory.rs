//! Checking an agent starts its program, so a check must start the program
//! a session would, in the directory a session would. A relative command
//! line is resolved in each session's own directory: with no directory to
//! check it in, nothing is started and the agent is reported as not
//! checked, saying why. Given a project, the server's agents are checked
//! in the project's root, where its sessions start them.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "common/project.rs"]
mod project;

use ac_protocol::AgentId;
use ac_protocol::ProjectId;
use ac_protocol::methods::{AgentProbe, AgentProbeParams};
use ac_protocol::model::{AgentInfo, Availability};
use ac_server::config::AgentDefinition;
use ac_server::testing::{TestClient, TestServer};
use project::*;
use serde_json::{Value, json};

fn with_command(id: &str, command: Value) -> AgentDefinition {
    let mut def = AgentDefinition::new(id, "rec", id);
    def.settings.insert("command".into(), command);
    def
}

async fn probe(c: &mut TestClient, id: &str, project: Option<&ProjectId>) -> AgentInfo {
    c.call::<AgentProbe>(AgentProbeParams {
        machine_id: None,
        agent_id: AgentId::from(id),
        project_id: project.cloned(),
    })
    .await
    .unwrap()
    .agent
}

#[tokio::test(start_paused = true)]
async fn a_relative_command_is_not_started_without_a_directory() {
    let rec = Recorder::new("rec");
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(with_command("rel", json!(["./bin/agent", "--acp"])))
        .agent(with_command("script", json!(["python3", "./agent.py"])))
        .agent(with_command("dist", json!(["node", "dist/agent.js"])))
        .agent(with_command("bare", json!(["my-agent", "--acp"])))
        .agent(with_command("abs", json!("/opt/agent/bin/agent")))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();

    for id in ["rel", "script", "dist"] {
        let a = probe(&mut c, id, None).await;
        assert_eq!(a.availability, Availability::NotProbed, "{a:?}");
        let m = a.probe.as_ref().unwrap().message.clone().unwrap();
        assert!(m.contains("relative"), "{m}");
        assert!(m.contains("each session's own directory"), "{m}");
        assert!(m.contains("absolute path"), "{m}");
        assert!(a.probed_at.is_some());
    }
    // Nothing was started for them.
    assert!(rec.probed().is_empty(), "{:?}", rec.probed());
    // The server's own start-up checks do not start them either.
    ts.server.probe_agents().await;
    let started: Vec<String> = rec
        .probed()
        .iter()
        .map(|p| p.agent_id.to_string())
        .collect();
    assert!(
        !started
            .iter()
            .any(|id| id == "rel" || id == "script" || id == "dist"),
        "{started:?}"
    );

    // A bare name on PATH and an absolute path are checked as before.
    for id in ["bare", "abs"] {
        let a = probe(&mut c, id, None).await;
        assert_eq!(a.availability, Availability::Available, "{a:?}");
    }
    assert!(rec.probed().iter().all(|p| p.cwd.is_none()));
}

#[tokio::test(start_paused = true)]
async fn with_a_project_the_servers_agent_is_checked_where_its_sessions_start_it() {
    let root = Root::new();
    let rec = Recorder::new("rec");
    let ts = TestServer::builder()
        .driver("rec", rec.clone())
        .agent(with_command("rel", json!(["./bin/agent"])))
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let p = add(&mut c, &root.root()).await;

    for trusted in [false, true] {
        if trusted {
            trust(&mut c, &p.id, true).await.unwrap();
        }
        let a = probe(&mut c, "rel", Some(&p.id)).await;
        assert_eq!(a.availability, Availability::Available, "{a:?}");
        let last = rec.probed().pop().unwrap();
        assert_eq!(last.agent_id.as_str(), "rel");
        assert_eq!(last.cwd.as_deref(), Some(root.root().as_str()));
        // The result is kept for the project, and the server's own entry
        // is unchanged.
        let listed = agents(&mut c, Some(&p.id)).await;
        assert_eq!(listed[0].availability, Availability::Available);
        let plain = agents(&mut c, None).await;
        let rel = plain.iter().find(|a| a.id.as_str() == "rel").unwrap();
        assert_eq!(rel.availability, Availability::NotProbed);

        // A session there starts it in the same directory, with the same
        // command line.
        create_in(&mut c, &p.id, "rel").await.unwrap();
        let open = rec.opened().pop().unwrap();
        assert_eq!(open.cwd, last.cwd.clone().unwrap());
        assert_eq!(
            open.agent_settings.get("command"),
            last.agent_settings.get("command")
        );
    }
}
