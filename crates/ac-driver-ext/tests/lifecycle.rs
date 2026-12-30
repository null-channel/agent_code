//! Routing, `ready` synthesis, environment, probe, shutdown, dropped
//! sessions, idle processes, stray events and driver-sent `fatal`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use ac_driver_api::Driver;
use ac_driver_ext::{ExtDriver, ExtDriverOptions};
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverError, DriverErrorCode, DriverEvent, DriverProbeParams};
use ac_protocol::model::{ConfigValue, StopReason};
use common::{Session, driver, open, options, ready_pid, require_node, settings};
use serde_json::json;

fn turn_completed(e: &DriverEvent) -> bool {
    matches!(e, DriverEvent::TurnCompleted(_))
}

async fn plain_turn(s: &mut Session) {
    s.start("hello").await.unwrap();
    match s.until(turn_completed).await {
        DriverEvent::TurnCompleted(t) => assert_eq!(t.stop_reason, StopReason::EndTurn),
        _ => unreachable!(),
    }
}

async fn close(mut s: Session) {
    s.session.take().unwrap().close().await.unwrap();
    s.validator.closed();
    assert!(s.drain_for(Duration::from_millis(50)).await.is_empty());
    let v = s.validator.finish();
    assert!(v.is_empty(), "{v:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_sessions_share_one_process_and_get_only_their_events() {
    let d = driver();
    let s = settings(&[], json!({}));
    let mut sessions = Vec::new();
    for _ in 0..6 {
        sessions.push(open(&d, s.clone()).await);
    }
    let mut pids = Vec::new();
    for s in &mut sessions {
        pids.push(ready_pid(&s.next().await));
    }
    pids.dedup();
    assert_eq!(pids.len(), 1);
    // Run turns on every session at once.
    let tasks: Vec<_> = sessions
        .into_iter()
        .map(|mut s| {
            tokio::spawn(async move {
                plain_turn(&mut s).await;
                plain_turn(&mut s).await;
                s
            })
        })
        .collect();
    for t in tasks {
        close(t.await.unwrap()).await;
    }
    assert_eq!(d.running_processes(), 1);
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ready_is_synthesised_from_the_open_result() {
    let d = driver();
    let mut s = open(&d, settings(&[], json!({"fixture": {"ready": false}}))).await;
    match s.next().await {
        DriverEvent::Ready(r) => {
            let token = r.resume_token.expect("token from the open result");
            assert!(token.0.starts_with("fx-"), "{token:?}");
            assert!(r.config.options.contains_key("pid"));
            assert!(r.capabilities.is_none());
        }
        other => panic!("expected ready, got {other:?}"),
    }
    assert!(s.s().capabilities().resume);
    plain_turn(&mut s).await;
    close(s).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_environment_is_the_servers_plus_the_settings() {
    let d = driver();
    let mut a = open(
        &d,
        settings(&[], json!({"env": {"AC_FIXTURE_MARKER": "one"}})),
    )
    .await;
    let mut b = open(
        &d,
        settings(&[], json!({"env": {"AC_FIXTURE_MARKER": "two"}})),
    )
    .await;
    let (ra, rb) = (a.next().await, b.next().await);
    for (e, marker) in [(&ra, "one"), (&rb, "two")] {
        let DriverEvent::Ready(r) = e else {
            panic!("expected ready")
        };
        assert_eq!(
            r.config.options.get("marker"),
            Some(&ConfigValue::String(marker.into()))
        );
        // Inherited from the server's environment.
        assert_eq!(
            r.config.options.get("has_path"),
            Some(&ConfigValue::Bool(true))
        );
    }
    // A different environment is a different process.
    assert_ne!(ready_pid(&ra), ready_pid(&rb));
    assert_eq!(d.running_processes(), 2);
    close(a).await;
    close(b).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_of_an_unknown_type_are_skipped() {
    let d = driver();
    let mut s = open(&d, settings(&[], json!({}))).await;
    let pid = ready_pid(&s.next().await);
    s.start("unknown").await.unwrap();
    s.until(turn_completed).await;
    // Not forwarded, and not a protocol error: no fatal, the session and
    // its process carry on.
    assert!(!s.events.iter().any(|e| !e.is_known()), "{:?}", s.events);
    assert_eq!(s.fatal_count(), 0);
    plain_turn(&mut s).await;
    close(s).await;
    let mut again = open(&d, settings(&[], json!({}))).await;
    assert_eq!(ready_pid(&again.next().await), pid);
    close(again).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_for_unknown_sessions_are_dropped() {
    let d = driver();
    let mut s = open(&d, settings(&[], json!({}))).await;
    let pid = ready_pid(&s.next().await);
    s.start("stray").await.unwrap();
    s.until(turn_completed).await;
    // The process survived and the session saw only its own events.
    assert!(
        !s.events
            .iter()
            .any(|e| matches!(e, DriverEvent::TurnStarted(t) if t.turn_id == "stray"))
    );
    plain_turn(&mut s).await;
    close(s).await;
    let mut again = open(&d, settings(&[], json!({}))).await;
    assert_eq!(ready_pid(&again.next().await), pid);
    close(again).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fatal_from_the_driver_ends_only_that_session() {
    let d = driver();
    let s = settings(&[], json!({}));
    let mut a = open(&d, s.clone()).await;
    let mut b = open(&d, s).await;
    a.next().await;
    b.next().await;
    a.start("fatal").await.unwrap();
    match a.until(|e| matches!(e, DriverEvent::Fatal(_))).await {
        DriverEvent::Fatal(f) => assert_eq!(f.error.code(), DriverErrorCode::Agent),
        _ => unreachable!(),
    }
    let r = a.start("hello").await;
    assert!(matches!(r, Err(DriverError::Crashed { .. })), "{r:?}");
    close(a).await;
    plain_turn(&mut b).await;
    close(b).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn probe_leaves_nothing_running() {
    let d = driver();
    let params = DriverProbeParams {
        agent_id: AgentId::from("fixture"),
        agent_settings: settings(&[], json!({})),
        cwd: None,
    };
    let report = d.probe(&params).await;
    assert!(report.installed, "{report:?}");
    assert_eq!(report.version.as_deref(), Some("1.0.0-fixture"));
    assert_eq!(d.running_processes(), 0);

    // With a session open, the probe reuses its process.
    let mut s = open(&d, settings(&[], json!({}))).await;
    s.next().await;
    assert!(d.probe(&params).await.installed);
    assert_eq!(d.running_processes(), 1);
    plain_turn(&mut s).await;
    close(s).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_ends_live_sessions_with_one_fatal() {
    let d = driver();
    let mut s = open(&d, settings(&[], json!({}))).await;
    s.next().await;
    s.start("long").await.unwrap();
    let started = Instant::now();
    d.shutdown().await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "exited without a kill"
    );
    s.until(|e| matches!(e, DriverEvent::Fatal(_))).await;
    s.drain_for(Duration::from_millis(100)).await;
    assert_eq!(s.fatal_count(), 1);
    close(s).await;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_driver_ignoring_shutdown_is_killed_after_the_grace_period() {
    require_node();
    let d = ExtDriver::with_options(ExtDriverOptions {
        shutdown_grace: Duration::from_millis(500),
        ..options()
    });
    let mut s = open(&d, settings(&["--ignore-shutdown"], json!({}))).await;
    let pid = ready_pid(&s.next().await);
    close(s).await;
    let started = Instant::now();
    d.shutdown().await;
    assert!(started.elapsed() >= Duration::from_millis(500));
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "driver process {pid} still running"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_session_sends_nothing_more() {
    let d = driver();
    let s = settings(&[], json!({}));
    let mut a = open(&d, s.clone()).await;
    let pid = ready_pid(&a.next().await);
    a.start("long").await.unwrap();
    a.drain_for(Duration::from_millis(100)).await;
    drop(a.session.take());
    // The driver ends the turn on the detached `session/close`; none of it
    // reaches the dropped session's channel.
    let after = a.drain_for(Duration::from_millis(300)).await;
    assert!(after.is_empty(), "{after:?}");
    // The process lives on for other sessions.
    let mut b = open(&d, s).await;
    assert_eq!(ready_pid(&b.next().await), pid);
    plain_turn(&mut b).await;
    close(b).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_process_is_shut_down_and_replaced() {
    require_node();
    let d = ExtDriver::with_options(ExtDriverOptions {
        idle_timeout: Some(Duration::from_millis(200)),
        ..options()
    });
    let mut a = open(&d, settings(&[], json!({}))).await;
    let pid = ready_pid(&a.next().await);
    close(a).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(d.running_processes(), 0);
    let mut b = open(&d, settings(&[], json!({}))).await;
    assert_ne!(ready_pid(&b.next().await), pid);
    plain_turn(&mut b).await;
    close(b).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_default_command_is_used_when_settings_name_none() {
    require_node();
    let d = ExtDriver::with_options(ExtDriverOptions {
        default_command: Some(vec!["node".into(), common::fixture()]),
        kind: "bundled".into(),
        ..options()
    });
    assert_eq!(d.descriptor().kind.as_str(), "bundled");
    let mut s = open(&d, serde_json::Map::new()).await;
    s.next().await;
    plain_turn(&mut s).await;
    close(s).await;
    d.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_abandoned_open_leaves_nothing_behind() {
    require_node();
    let d = ExtDriver::with_options(ExtDriverOptions {
        idle_timeout: Some(Duration::from_millis(200)),
        ..options()
    });
    let s = settings(&[], json!({"fixture": {"open_delay_ms": 3000}}));
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    // The server gives up on the open (its future is dropped) while the
    // driver has already sent `ready` but not answered.
    let open = d.open(
        common::open_params(s),
        std::sync::Arc::new(ac_driver_api::NullHost),
        tx,
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(1000), open)
            .await
            .is_err()
    );
    // Nothing reaches the channel, and the channel closes.
    let got = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("the abandoned session's channel stays open");
    assert!(got.is_none(), "{got:?}");
    // The session is no longer routed, so the process goes idle and stops.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(d.running_processes(), 0);
    d.shutdown().await;
}

#[tokio::test]
async fn supervised_processes_never_share_across_workspaces() {
    let driver = driver().with_command_builder(|spec| {
        let mut cmd = tokio::process::Command::new(&spec.program);
        cmd.args(&spec.args).current_dir(spec.cwd.as_ref().unwrap());
        Ok(cmd)
    });
    let settings = settings(&[], json!({}));
    let mut first = open(&driver, settings.clone()).await;
    let mut params = common::open_params(settings);
    params.cwd = env!("CARGO_MANIFEST_DIR").to_owned();
    let mut second = common::open_with(&driver, params).await;
    assert_ne!(
        ready_pid(&first.next().await),
        ready_pid(&second.next().await)
    );
    close(first).await;
    close(second).await;
    driver.shutdown().await;
}

#[tokio::test]
async fn a_deadline_retires_an_open_process_and_prevents_relaunch() {
    let driver = driver().with_deadline(Some(tokio::time::Instant::now() + Duration::from_secs(2)));
    let mut session = open(&driver, settings(&[], json!({}))).await;
    let event = session.until(|e| matches!(e, DriverEvent::Fatal(_))).await;
    let DriverEvent::Fatal(e) = event else {
        unreachable!()
    };
    assert!(
        e.error
            .to_string()
            .contains("temporary sandbox access expired")
    );
    assert_eq!(driver.running_processes(), 0);
    let report = driver
        .probe(&DriverProbeParams {
            agent_id: AgentId::from("test"),
            agent_settings: settings(&[], json!({})),
            cwd: None,
        })
        .await;
    assert!(!report.installed);
    driver.shutdown().await;
}
