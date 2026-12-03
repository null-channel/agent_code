//! Scenarios about one session's turns: requests, interrupts, a crash, and
//! two clients sharing a session.

use serde_json::json;

use super::{
    Scenario, create, default_setup, editor, opened_request, option, prompt_for, respond, run_turn,
    start, web,
};
use crate::recorder::{FixtureError, Recorder};

pub(super) fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "permission_allowed",
            description: "A command behind a permission request; the client allows it once.",
            script: "permission",
            scripts: &["permission"],
            setup: default_setup,
            runner: custom!(permission_allowed),
        },
        Scenario {
            name: "permission_denied",
            description: "A command behind a permission request; the client denies it and the tool call is cancelled.",
            script: "permission",
            scripts: &["permission"],
            setup: default_setup,
            runner: custom!(permission_denied),
        },
        Scenario {
            name: "question",
            description: "A question request with a choice and free text; the reply echoes the answers.",
            script: "question",
            scripts: &["question"],
            setup: default_setup,
            runner: custom!(question),
        },
        Scenario {
            name: "interrupted_turn",
            description: "A running command; the client interrupts and the turn ends interrupted.",
            script: "interrupt",
            scripts: &["interrupt"],
            setup: default_setup,
            runner: custom!(interrupted_turn),
        },
        Scenario {
            name: "driver_crash_resume",
            description: "The agent process crashes mid-turn (turn failed, session error); the next turn resumes the conversation.",
            script: "fatal",
            scripts: &["plain", "fatal", "history"],
            setup: default_setup,
            runner: custom!(driver_crash_resume),
        },
        Scenario {
            name: "two_clients",
            description: "Two clients on one session: the editor starts a turn, the web client answers its permission request.",
            script: "permission",
            scripts: &["permission"],
            setup: default_setup,
            runner: custom!(two_clients),
        },
    ]
}

async fn permission(rec: &mut Recorder, choice: &str) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Permission").await?;
    a.subscribe(&sid, None, None).await?;
    start(
        &mut a,
        &sid,
        &prompt_for("permission", "Clean the build directory"),
    )
    .await?;
    let events = a.until("request.opened").await?;
    let rid = opened_request(&events)?;
    a.settle().await?;
    a.checkpoint("request_open");
    respond(&mut a, &sid, &rid, option(choice)).await?;
    a.until("turn.completed").await?;
    a.settle().await
}

async fn permission_allowed(rec: &mut Recorder) -> Result<(), FixtureError> {
    permission(rec, "allow").await
}

async fn permission_denied(rec: &mut Recorder) -> Result<(), FixtureError> {
    permission(rec, "deny").await
}

async fn question(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Question").await?;
    a.subscribe(&sid, None, None).await?;
    start(&mut a, &sid, &prompt_for("question", "Set up the release")).await?;
    let events = a.until("request.opened").await?;
    let rid = opened_request(&events)?;
    a.settle().await?;
    a.checkpoint("request_open");
    let answers = json!({"type": "answers", "answers": {
        "branch": {"option_ids": ["dev"]},
        "note": {"option_ids": [], "text": "Run the tests first"}
    }});
    respond(&mut a, &sid, &rid, answers).await?;
    a.until("turn.completed").await?;
    a.settle().await
}

async fn interrupted_turn(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Interrupt").await?;
    a.subscribe(&sid, None, None).await?;
    start(
        &mut a,
        &sid,
        &prompt_for("interrupt", "Wait for a long time"),
    )
    .await?;
    a.until("item.delta").await?;
    a.settle().await?;
    a.checkpoint("running");
    a.call("turn/interrupt", json!({"session_id": sid})).await?;
    a.until("turn.completed").await?;
    a.settle().await
}

async fn driver_crash_resume(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let sid = create(rec, &mut a, "Crash").await?;
    a.subscribe(&sid, None, None).await?;
    run_turn(&mut a, &sid, &prompt_for("plain", "first prompt")).await?;
    run_turn(&mut a, &sid, &prompt_for("fatal", "Build it")).await?;
    a.checkpoint("after_crash");
    run_turn(&mut a, &sid, &prompt_for("history", "What did I ask?")).await?;
    Ok(())
}

async fn two_clients(rec: &mut Recorder) -> Result<(), FixtureError> {
    let mut a = editor(rec).await?;
    let mut b = web(rec).await?;
    let sid = create(rec, &mut a, "Shared").await?;
    a.subscribe(&sid, None, None).await?;
    b.subscribe(&sid, None, None).await?;
    start(
        &mut a,
        &sid,
        &prompt_for("permission", "Clean the build directory"),
    )
    .await?;
    a.until("request.opened").await?;
    let events = b.until("request.opened").await?;
    let rid = opened_request(&events)?;
    a.settle().await?;
    b.settle().await?;
    a.checkpoint("request_open");
    b.checkpoint("request_open_b");
    respond(&mut b, &sid, &rid, option("allow")).await?;
    b.until("turn.completed").await?;
    a.until("turn.completed").await?;
    a.settle().await?;
    b.settle().await
}
