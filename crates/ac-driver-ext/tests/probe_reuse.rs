//! A probe, with or without a directory, reuses the process a session
//! started for a program found on `PATH`: sessions resolve a bare name to
//! its path on `PATH`, and so must a probe, or it starts a second process
//! for the same program.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::os::unix::fs::PermissionsExt;

use ac_driver_api::Driver;
use ac_protocol::AgentId;
use ac_protocol::driver::DriverProbeParams;
use common::{driver, fixture, open};
use serde_json::{Map, json};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_probe_reuses_the_session_process_for_a_bare_name() {
    let d = driver();
    let dir = tempfile::tempdir().unwrap();
    let started = dir.path().join("started");
    let exe = dir.path().join("agentcode-fixture-driver");
    std::fs::write(
        &exe,
        format!(
            "#!/bin/sh\necho x >> '{}'\nexec node '{}' \"$@\"\n",
            started.display(),
            fixture()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        dir.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut settings = Map::new();
    settings.insert("command".into(), json!(["agentcode-fixture-driver"]));
    settings.insert("env".into(), json!({ "PATH": path }));

    let mut s = open(&d, settings.clone()).await;
    s.next().await;
    let starts = || std::fs::read_to_string(&started).unwrap().lines().count();
    assert_eq!(starts(), 1);
    for cwd in [None, Some(dir.path().to_string_lossy().into_owned())] {
        let params = DriverProbeParams {
            agent_id: AgentId::from("fixture"),
            agent_settings: settings.clone(),
            cwd,
        };
        let r = d.probe(&params).await;
        assert!(r.installed, "{r:?}");
        assert_eq!(r.version.as_deref(), Some("1.0.0-fixture"));
        assert_eq!(starts(), 1, "the probe started a second process");
    }
    s.session.take().unwrap().close().await.unwrap();
    d.shutdown().await;
}
