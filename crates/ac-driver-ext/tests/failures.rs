//! A driver process that crashes, hangs, writes garbage or oversized lines,
//! speaks the wrong protocol version or dies at start.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use ac_driver_api::{Driver, NullHost};
use ac_driver_ext::{ExtDriver, ExtDriverOptions};
use ac_protocol::AgentId;
use ac_protocol::driver::{
    DriverError, DriverErrorCode, DriverEvent, DriverProbeParams, ProbeReport,
};
use common::{Session, open, open_params, options, ready_pid, require_node, settings};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

fn is_fatal(e: &DriverEvent) -> bool {
    matches!(e, DriverEvent::Fatal(_))
}

fn fatal_error(e: &DriverEvent) -> &DriverError {
    match e {
        DriverEvent::Fatal(f) => &f.error,
        other => panic!("expected fatal, got {other:?}"),
    }
}

fn host(opts: ExtDriverOptions) -> ExtDriver {
    require_node();
    ExtDriver::with_options(opts)
}

/// Opens two sessions on one process; returns them and the process id.
async fn two_sessions(d: &ExtDriver) -> (Session, Session, u64) {
    let s = settings(&[], json!({}));
    let mut a = open(d, s.clone()).await;
    let mut b = open(d, s).await;
    let pa = ready_pid(&a.next().await);
    let pb = ready_pid(&b.next().await);
    assert_eq!(pa, pb, "both sessions share one process");
    (a, b, pa)
}

/// After the process died: each session got exactly one `fatal` (code
/// `crashed`), nothing follows it, later calls fail with `crashed`, close
/// is fine, and the next open gets a fresh process.
async fn assert_process_died(
    d: &ExtDriver,
    mut a: Session,
    mut b: Session,
    old_pid: u64,
) -> String {
    let fa = a.until(is_fatal).await;
    let fb = b.until(is_fatal).await;
    assert_eq!(fatal_error(&fa).code(), DriverErrorCode::Crashed, "{fa:?}");
    assert_eq!(fatal_error(&fb).code(), DriverErrorCode::Crashed, "{fb:?}");
    let reason = fatal_error(&fa).message().to_owned();
    a.drain_for(Duration::from_millis(300)).await;
    b.drain_for(Duration::from_millis(300)).await;
    assert_eq!(a.fatal_count(), 1);
    assert_eq!(b.fatal_count(), 1);

    let r = a.start("hello").await;
    assert!(matches!(r, Err(DriverError::Crashed { .. })), "{r:?}");
    let r = b.s().interrupt().await;
    assert!(matches!(r, Err(DriverError::Crashed { .. })), "{r:?}");
    let r = b.s().set_config("model", "fast".into()).await;
    assert!(matches!(r, Err(DriverError::Crashed { .. })), "{r:?}");

    for mut s in [a, b] {
        s.session.take().unwrap().close().await.unwrap();
        s.validator.closed();
        assert!(s.drain_for(Duration::from_millis(100)).await.is_empty());
        let violations = s.validator.finish();
        assert!(violations.is_empty(), "{violations:?}");
    }

    let mut fresh = open(d, settings(&[], json!({}))).await;
    let pid = ready_pid(&fresh.next().await);
    assert_ne!(pid, old_pid, "the next open starts a fresh process");
    fresh.start("hello").await.unwrap();
    fresh
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    fresh.session.take().unwrap().close().await.unwrap();
    d.shutdown().await;
    reason
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_mid_turn_ends_every_session_once() {
    let d = host(options());
    let (mut a, b, pid) = two_sessions(&d).await;
    a.start("crash").await.unwrap();
    let reason = assert_process_died(&d, a, b, pid).await;
    assert!(reason.contains("exited"), "{reason}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hung_driver_times_out_and_is_replaced() {
    let d = host(ExtDriverOptions {
        request_timeout: Duration::from_millis(800),
        ..options()
    });
    let (mut a, b, pid) = two_sessions(&d).await;
    let r = a.start("hang").await;
    match r {
        Err(DriverError::Crashed { message }) => {
            assert!(message.contains("did not answer `turn/start`"), "{message}");
        }
        other => panic!("expected crashed, got {other:?}"),
    }
    assert_process_died(&d, a, b, pid).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn garbage_output_is_a_protocol_error() {
    let d = host(options());
    let (mut a, b, pid) = two_sessions(&d).await;
    a.start("garbage").await.unwrap();
    let reason = assert_process_died(&d, a, b, pid).await;
    assert!(reason.contains("protocol error"), "{reason}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_oversized_line_is_a_protocol_error() {
    let d = host(ExtDriverOptions {
        max_line_bytes: 64 * 1024,
        ..options()
    });
    let (mut a, b, pid) = two_sessions(&d).await;
    a.start("huge").await.unwrap();
    let reason = assert_process_died(&d, a, b, pid).await;
    assert!(reason.contains("exceeded 65536 bytes"), "{reason}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_protocol_version_is_refused() {
    let d = host(options());
    let s = settings(&["--protocol=99"], json!({}));
    let (tx, mut rx) = mpsc::channel(16);
    let r = d.open(open_params(s.clone()), Arc::new(NullHost), tx).await;
    let e = r.err().expect("open must fail");
    assert!(e.message().contains("protocol version 99"), "{e}");
    assert!(rx.try_recv().is_err(), "a failed open sends nothing");
    assert_eq!(d.running_processes(), 0);

    // It started, then refused the handshake: failing, not "not installed".
    let report = d.probe(&probe_params(s)).await;
    assert!(failing(&report), "{report:?}");
    assert!(report.message.unwrap().contains("protocol version 99"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_driver_that_dies_at_start_fails_the_open() {
    let d = host(options());
    let (tx, mut rx) = mpsc::channel(16);
    let r = d
        .open(
            open_params(settings(&["--exit-at-start"], json!({}))),
            Arc::new(NullHost),
            tx,
        )
        .await;
    match r {
        Err(DriverError::Crashed { message }) => assert!(
            message.contains("exit") || message.contains("closed"),
            "{message}"
        ),
        Err(e) => panic!("expected crashed, got {e}"),
        Ok(_) => panic!("open must fail"),
    }
    assert!(rx.try_recv().is_err());

    // A probe of a program that starts and exits reports it failing, with
    // the reason.
    let report = d
        .probe(&probe_params(settings(&["--exit-at-start"], json!({}))))
        .await;
    assert!(failing(&report), "{report:?}");
    let message = report.message.unwrap();
    assert!(
        message.contains("exit") || message.contains("closed"),
        "{message}"
    );
    assert_eq!(d.running_processes(), 0);
}

/// What the server reads as failing: installed, a reason, nothing learned.
fn failing(r: &ProbeReport) -> bool {
    r.installed && r.message.is_some() && r.authenticated.is_none() && r.capabilities.is_none()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_program_is_not_installed() {
    let d = host(options());
    let mut s = Map::new();
    s.insert(
        "command".into(),
        json!(["/nonexistent/agentcode-test-driver"]),
    );
    let (tx, _rx) = mpsc::channel(16);
    let r = d.open(open_params(s.clone()), Arc::new(NullHost), tx).await;
    assert!(matches!(r, Err(DriverError::NotInstalled { .. })));
    let report = d.probe(&probe_params(s)).await;
    assert!(!report.installed);
    assert!(report.message.is_some());

    // Settings without a command are invalid params, and probe says so.
    let (tx, _rx) = mpsc::channel(16);
    let r = d
        .open(open_params(Map::new()), Arc::new(NullHost), tx)
        .await;
    assert!(matches!(r, Err(DriverError::InvalidParams { .. })));
    assert!(!d.probe(&probe_params(Map::new())).await.installed);
}

fn probe_params(agent_settings: Map<String, Value>) -> DriverProbeParams {
    DriverProbeParams {
        agent_id: AgentId::from("fixture"),
        agent_settings,
        cwd: None,
    }
}
