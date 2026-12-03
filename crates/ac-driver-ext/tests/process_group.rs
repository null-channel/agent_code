//! The fixture driver started with `--grandchild`, which starts a
//! long-lived `sleep` sharing its stdout: whenever the host stops the driver
//! (the session is dropped and the process goes idle, or the host is
//! dropped), the grandchild goes too; and a driver that exits while the
//! grandchild lives still ends its session with one prompt `fatal`.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ac_driver_ext::{ExtDriver, ExtDriverOptions};
use ac_protocol::driver::{DriverErrorCode, DriverEvent};
use common::{open, options, require_node, settings};
use nix::sys::signal::{Signal, kill, killpg};
use nix::unistd::Pid;
use serde_json::json;

/// Kills whatever a test started, even when it fails.
struct Scratch {
    dir: PathBuf,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(pid) = read_pid(&self.dir, "harness") {
            let _ = killpg(pid, Signal::SIGKILL);
            let _ = kill(pid, Signal::SIGKILL);
        }
        if let Some(pid) = read_pid(&self.dir, "grandchild") {
            let _ = kill(pid, Signal::SIGKILL);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn scratch(test: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!("ac-driver-ext-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Scratch { dir }
}

fn read_pid(dir: &Path, name: &str) -> Option<Pid> {
    let s = std::fs::read_to_string(dir.join(name)).ok()?;
    s.trim().parse().ok().map(Pid::from_raw)
}

/// True while the process exists and is not a zombie.
fn running(pid: Pid) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .is_some_and(|state| state != "Z" && state != "X"),
        Err(_) => false,
    }
}

async fn pids(dir: &Path) -> (Pid, Pid) {
    for _ in 0..500 {
        if let (Some(h), Some(g)) = (read_pid(dir, "harness"), read_pid(dir, "grandchild")) {
            return (h, g);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the fixture never wrote its pids");
}

async fn gone_within(pid: Pid, limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if !running(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    !running(pid)
}

fn host(idle: Option<Duration>) -> ExtDriver {
    require_node();
    ExtDriver::with_options(ExtDriverOptions {
        idle_timeout: idle,
        ..options()
    })
}

fn grandchild_settings(dir: &Path) -> serde_json::Map<String, serde_json::Value> {
    let flag = format!("--grandchild={}", dir.display());
    settings(&[&flag], json!({}))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_session_leaves_no_process_once_the_driver_goes_idle() {
    let c = scratch("idle");
    let d = host(Some(Duration::from_millis(50)));
    let mut s = open(&d, grandchild_settings(&c.dir)).await;
    s.next().await;
    let (harness, grandchild) = pids(&c.dir).await;
    assert!(running(harness) && running(grandchild));

    drop(s);
    assert!(
        gone_within(harness, Duration::from_secs(10)).await,
        "the driver outlived its last session"
    );
    assert!(
        gone_within(grandchild, Duration::from_secs(10)).await,
        "the driver's child outlived it"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_the_host_and_its_sessions_stops_the_whole_group() {
    let c = scratch("drop");
    let d = host(None);
    let mut s = open(&d, grandchild_settings(&c.dir)).await;
    s.next().await;
    let (harness, grandchild) = pids(&c.dir).await;

    drop(s);
    drop(d);
    assert!(gone_within(harness, Duration::from_secs(5)).await);
    assert!(
        gone_within(grandchild, Duration::from_secs(5)).await,
        "the driver's child outlived it"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_driver_that_exits_while_its_child_holds_stdout_ends_the_session() {
    let c = scratch("exit");
    let d = host(None);
    let mut s = open(&d, grandchild_settings(&c.dir)).await;
    s.next().await;
    let (harness, grandchild) = pids(&c.dir).await;

    // `crash` exits the driver (status 3) mid-turn; `sleep` keeps its stdout.
    s.start("crash").await.unwrap();
    let started = Instant::now();
    let fatal = s.until(|e| matches!(e, DriverEvent::Fatal(_))).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    match fatal {
        DriverEvent::Fatal(f) => assert_eq!(f.error.code(), DriverErrorCode::Crashed),
        _ => unreachable!(),
    }
    s.drain_for(Duration::from_millis(300)).await;
    assert_eq!(s.fatal_count(), 1);
    assert!(gone_within(harness, Duration::from_secs(5)).await);
    assert!(
        gone_within(grandchild, Duration::from_secs(5)).await,
        "the driver's child outlived it"
    );
    drop(s);
    d.shutdown().await;
}
