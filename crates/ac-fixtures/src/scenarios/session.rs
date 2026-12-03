//! Scenarios about sessions as a whole: revert, fork, the server feed and
//! errors.

use std::time::Duration;

use ac_protocol::{ErrorCode, ErrorObject};
use ac_server::PeerInfo;
use serde_json::{Value, json};

use super::{
    Scenario, create, default_setup, editor, opened_request, option, prompt_for, respond, run_turn,
    start, web,
};
use crate::recorder::{FixtureError, RecClient, Recorder, ServerSetup};

fn with_workspace() -> ServerSetup {
    ServerSetup {
        limits: None,
        workspace: true,
    }
}

pub(super) fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "revert",
            description: "Three turns with checkpoints; a revert to the second rewinds the last two (turns.rewound), and the next turn no longer sees them.",
            script: "permission",
            scripts: &["plain", "permission", "history"],
            setup: with_workspace,
            runner: custom!(revert),
        },
        Scenario {
            name: "fork",
            description: "A fork from the first of two turns: a new session holding that turn, whose next turn sees only it.",
            script: "history",
            scripts: &["plain", "history"],
            setup: default_setup,
            runner: custom!(fork),
        },
        Scenario {
            name: "server_feed",
            description: "The server feed while another client creates, renames, runs and deletes a session.",
            script: "plain",
            scripts: &["plain"],
            setup: default_setup,
            runner: custom!(server_feed),
        },
        Scenario {
            name: "errors",
            description: "Errors: a call before initialize, an unknown method, an unknown id, invalid params, a missing scope, and a conflict.",
            script: "interrupt",
            scripts: &["interrupt"],
            setup: default_setup,
            runner: custom!(errors),
        },
    ]
}

/// A permission turn during which the "agent" writes files.
async fn writing_turn(
    rec: &Recorder,
    a: &mut RecClient,
    sid: &str,
    prompt: &str,
    files: &[(&str, &str)],
) -> Result<String, FixtureError> {
    let tid = start(a, sid, &prompt_for("permission", prompt)).await?;
    let events = a.until("request.opened").await?;
    let rid = opened_request(&events)?;
    if let Some(ws) = &rec.workspace {
        for (p, content) in files {
            ws.write(p, content);
        }
    }
    respond(a, sid, &rid, option("allow")).await?;
    a.until("turn.completed").await?;
    a.settle().await?;
    Ok(tid)
}

async fn revert(rec: &mut Recorder) -> Result<(), FixtureError> {
    if let Some(ws) = &rec.workspace {
        ws.write("notes.txt", "v1\n");
    }
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Revert").await?;
    a.subscribe(&sid, None, None).await?;
    run_turn(&mut a, &sid, &prompt_for("plain", "first")).await?;
    let t2 = writing_turn(
        rec,
        &mut a,
        &sid,
        "second",
        &[("notes.txt", "v2\n"), ("new.txt", "new\n")],
    )
    .await?;
    writing_turn(rec, &mut a, &sid, "third", &[("notes.txt", "v3\n")]).await?;
    a.checkpoint("before_revert");
    a.call(
        "workspace/revert",
        json!({"session_id": sid, "to_turn": t2}),
    )
    .await?;
    a.until("turns.rewound").await?;
    a.settle().await?;
    a.checkpoint("after_revert");
    run_turn(&mut a, &sid, &prompt_for("history", "What is left?")).await?;
    Ok(())
}

async fn fork(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Original").await?;
    a.subscribe(&sid, None, None).await?;
    let t1 = run_turn(&mut a, &sid, &prompt_for("plain", "alpha")).await?;
    run_turn(&mut a, &sid, &prompt_for("plain", "beta")).await?;
    let r = a
        .call(
            "session/fork",
            json!({"session_id": sid, "turn_id": t1, "title": "Forked"}),
        )
        .await?;
    let fid = r
        .get("session")
        .and_then(|s| s.get("id"))
        .and_then(Value::as_str)
        .ok_or_else(|| FixtureError::Unexpected(format!("no session in {r}")))?
        .to_owned();
    a.subscribe(&fid, None, None).await?;
    a.checkpoint("forked");
    run_turn(&mut a, &fid, &prompt_for("history", "What came before?")).await?;
    Ok(())
}

async fn server_feed(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = rec.client("a", "agentcode.desktop", "desktop").await?;
    a.call("server/subscribe", json!({})).await?;
    let mut b = web(rec).await?;
    let sid = create(rec, &mut b, "Fed").await?;
    a.until("session.created").await?;
    b.call(
        "session/update",
        json!({"session_id": sid, "title": "Renamed"}),
    )
    .await?;
    a.until("session.changed").await?;
    start(&mut b, &sid, &prompt_for("plain", "hello")).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    b.call("session/delete", json!({"session_id": sid})).await?;
    a.until("session.deleted").await?;
    a.settle().await?;
    b.settle().await
}

/// Fails the recording when an error is not the one the scenario shows.
fn expect(e: ErrorObject, code: ErrorCode) -> Result<(), FixtureError> {
    if e.code == code {
        Ok(())
    } else {
        Err(FixtureError::Unexpected(format!(
            "expected error {code:?}, got {e:?}"
        )))
    }
}

async fn errors(rec: &mut Recorder) -> Result<(), FixtureError> {
    // A call before initialize: refused, and the connection is closed.
    let mut x = rec.raw_client("x", "agentcode.cli", "cli", PeerInfo::trusted_local());
    expect(
        x.call_err("session/list", json!({})).await?,
        ErrorCode::UNAUTHENTICATED,
    )?;
    x.wait_closed("closed").await?;

    let mut a = editor(rec).await?;
    expect(
        a.call_err("session/frobnicate", json!({})).await?,
        ErrorCode::METHOD_NOT_FOUND,
    )?;
    expect(
        a.call_err("session/get", json!({"session_id": "ses_missing"}))
            .await?,
        ErrorCode::NOT_FOUND,
    )?;
    let token = a
        .call(
            "auth/token/create",
            json!({"name": "read-only", "scopes": ["read"]}),
        )
        .await?;
    let secret = token
        .get("secret")
        .and_then(Value::as_str)
        .ok_or_else(|| FixtureError::Unexpected("no secret".into()))?
        .to_owned();
    let sid = create(rec, &mut a, "Errors").await?;
    expect(
        a.call_err("turn/start", json!({"session_id": sid, "input": []}))
            .await?,
        ErrorCode::INVALID_PARAMS,
    )?;

    // A network client whose token lacks `operate`.
    let mut r = rec.raw_client(
        "r",
        "agentcode.web",
        "web",
        PeerInfo::network(Some("192.0.2.10:52000".into())),
    );
    r.set_token(&secret);
    r.initialize().await?;
    expect(
        r.call_err(
            "turn/start",
            json!({"session_id": sid, "input": super::text_input("hello")}),
        )
        .await?,
        ErrorCode::FORBIDDEN,
    )?;

    // A second turn while one is running.
    a.subscribe(&sid, None, None).await?;
    start(&mut a, &sid, &prompt_for("interrupt", "Wait")).await?;
    a.until("item.delta").await?;
    expect(
        a.call_err(
            "turn/start",
            json!({"session_id": sid, "input": super::text_input("another")}),
        )
        .await?,
        ErrorCode::CONFLICT,
    )?;
    a.call("turn/interrupt", json!({"session_id": sid})).await?;
    a.until("turn.completed").await?;
    a.settle().await?;
    r.settle().await
}
