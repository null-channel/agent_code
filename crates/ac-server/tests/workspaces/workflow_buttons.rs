//! Run one project button in multiple worktrees without involving an agent.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;
use std::time::Duration;

use ac_server::ServerConfig;
use ac_server::testing::TestClient;
use serde_json::{Value, json};

async fn status(c: &mut TestClient, session: &Value) -> Value {
    let result = c
        .request("workflow/get", json!({"session_id":session["id"]}))
        .await
        .unwrap();
    assert_eq!(result["session_id"], session["id"]);
    result["runs"][0]["status"].clone()
}

async fn wait(c: &mut TestClient, session: &Value, prefix: &str) {
    for _ in 0..300 {
        if status(c, session)
            .await
            .as_str()
            .is_some_and(|s| s.starts_with(prefix))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("wanted {prefix}, got {}", status(c, session).await);
}

#[tokio::test]
async fn project_button_queues_and_reports_each_session_independently() {
    let repo = crate::common::git::Repo::new();
    let ts = repo
        .server()
        .server_config(ServerConfig {
            workflow_editor: true,
            config_dir: repo.data.display().to_string(),
            ..ServerConfig::default()
        })
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    c.request(
        "project/trust",
        json!({"project_id":ts.project.id,"trusted":true}),
    )
    .await
    .unwrap();
    let mut sessions = Vec::new();
    for branch in ["first", "second"] {
        let session = c
            .request(
                "session/create",
                json!({
                    "project_id":ts.project.id, "agent_id":"mock",
                    "workspace":{"mode":"worktree","branch":branch}
                }),
            )
            .await
            .unwrap()["session"]
            .clone();
        sessions.push(session);
    }
    let a = &sessions[0];
    let b = &sessions[1];
    let first = Path::new(a["workspace"]["path"].as_str().unwrap());
    let second = Path::new(b["workspace"]["path"].as_str().unwrap());
    fs::write(second.join("ready"), "").unwrap();
    fs::write(second.join("fail"), "").unwrap();

    let current = c.request("workflow/get", json!({})).await.unwrap();
    let saved = c.request("workflow/set",json!({
        "revision":current["revision"],
        "workflows":{"hooks":[{
            "on":["manual"],"workspace":true,"project_id":ts.project.id,
            "command":["/bin/sh","-c","while ! test -f ready; do sleep 0.02; done; printf %s \"$AGENTCODE_SESSION_ID\" > result"],
            "next_commands":[["/bin/sh","-c","test ! -f fail"]]
        }]}
    })).await.unwrap();
    let run = |s: &Value, ticket: u64| {
        json!({
            "session_id":s["id"], "index":0, "revision":saved["revision"], "ticket":ticket
        })
    };
    c.request("workflow/run", run(a, 0)).await.unwrap();
    wait(&mut c, a, "Running · step 1 of 2").await;
    assert!(status(&mut c, b).await.is_null());
    assert!(c.request("workflow/run", run(a, 1)).await.is_err());
    c.request("workflow/run", run(b, 1)).await.unwrap();
    assert_eq!(status(&mut c, b).await, "Queued");
    let activity = c.request("workflow/activity", json!({})).await.unwrap();
    assert_eq!(
        activity,
        json!({"sessions": {
            (a["id"].as_str().unwrap()): {"running":1,"queued":0},
            (b["id"].as_str().unwrap()): {"running":0,"queued":1}
        }})
    );
    fs::write(first.join("ready"), "").unwrap();
    wait(&mut c, b, "Failed · step 2").await;
    assert_eq!(status(&mut c, a).await, "Succeeded");
    assert_eq!(
        c.request("workflow/activity", json!({})).await.unwrap(),
        json!({"sessions":{}})
    );
    assert!(!repo.root.join("result").exists());
    for (session, path) in [(a, first), (b, second)] {
        assert_eq!(
            fs::read_to_string(path.join("result")).unwrap(),
            session["id"]
        );
        let current = c
            .request("session/get", json!({"session_id":session["id"]}))
            .await
            .unwrap();
        assert_eq!(current["session"]["last_seq"], session["last_seq"]);
        assert_eq!(current["session"]["archived"], false);
    }
}

#[tokio::test]
async fn deployments_need_explicit_review_and_active_sandbox_before_vault_access() {
    let repo = crate::common::git::Repo::new();
    let ts = repo
        .server()
        .server_config(ServerConfig {
            workflow_editor: true,
            config_dir: repo.data.display().to_string(),
            ..ServerConfig::default()
        })
        .start()
        .await
        .unwrap();
    let mut c = ts.client().await.unwrap();
    let session = c
        .request(
            "session/create",
            json!({"project_id":ts.project.id, "agent_id":"mock"}),
        )
        .await
        .unwrap()["session"]
        .clone();
    let current = c.request("workflow/get", json!({})).await.unwrap();
    let hook = json!({"on":["manual"],"project_id":ts.project.id,"deployment":{
        "push":{"secret":"registry","image":"registry.digitalocean.com/team/web:prod"},
        "ssh":{"secret":"deploy","host":"app.example.org","user":"deploy","port":22,"script":"/usr/local/bin/deploy"}
    }});
    let set = |hook: Value| json!({"revision":current["revision"],"workflows":{"hooks":[hook]}});
    for (field, value) in [
        ("on", json!(["*"])),
        ("project_id", Value::Null),
        ("workspace", json!(true)),
        ("command", json!(["/bin/true"])),
        ("next_commands", json!([["/bin/true"]])),
        ("archive", json!(true)),
        ("commit_push_archive", json!(true)),
        ("deployment", json!({})),
    ] {
        let mut bad = hook.clone();
        bad[field] = value;
        assert!(
            c.request("workflow/set", set(bad)).await.is_err(),
            "{field}"
        );
    }
    for (step, field, value) in [
        (
            "push",
            "image",
            "registry.digitalocean.com.evil/team/app:v1",
        ),
        ("push", "image", "registry.digitalocean.com/team/app"),
        ("push", "image", "registry.digitalocean.com/team/../app:tag"),
        (
            "push",
            "image",
            "registry.digitalocean.com/team/app:tag?tag=other",
        ),
        ("ssh", "host", "-oProxyCommand=bad"),
        ("ssh", "script", "/bin/true; echo bad"),
        ("ssh", "script", "/bin/../bin/sh"),
        ("ssh", "secret", "docr:registry"),
    ] {
        let mut bad = hook.clone();
        bad["deployment"][step][field] = json!(value);
        assert!(
            c.request("workflow/set", set(bad)).await.is_err(),
            "{field}"
        );
    }
    let saved = c.request("workflow/set", set(hook.clone())).await.unwrap();
    assert_eq!(
        saved["workflows"]["hooks"][0]["deployment"],
        hook["deployment"]
    );
    let mut run =
        json!({"revision":saved["revision"],"ticket":0,"index":0,"session_id":session["id"]});
    assert!(c.request("workflow/run", run.clone()).await.is_err());
    run["confirm_deployment"] = json!(true);
    c.request("workflow/run", run).await.unwrap();
    wait(&mut c, &session, "Failed · enable the project sandbox").await;
    assert!(!repo.data.join("secrets.v1").exists());
}
