//! Probing with a directory: the host passes it through to the driver, and
//! a relative driver command runs the program from that directory (and
//! starts it there), never a same-named decoy in the server's (here: the
//! test's) own working directory. Without a directory the probe behaves as
//! before. A program that starts and exits is failing; a missing one is not
//! installed.
//!
//! One test in its own binary: it changes the process's working directory.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use ac_driver_api::Driver;
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverProbeParams, ProbeReport};
use common::{driver, fixture};
use serde_json::{Map, Value, json};

fn write_exe(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A wrapper running the fixture driver, after `before`.
fn wrapper(before: &str) -> String {
    format!(
        "#!/bin/sh\n{before}\nexec node '{}' --probe-cwd \"$@\"\n",
        fixture()
    )
}

fn params(command: Value, cwd: Option<&Path>) -> DriverProbeParams {
    let mut settings = Map::new();
    settings.insert("command".into(), command);
    DriverProbeParams {
        agent_id: AgentId::from("fixture"),
        agent_settings: settings,
        cwd: cwd.map(|c| c.to_string_lossy().into_owned()),
    }
}

/// What the server reads as failing: installed, a reason, nothing learned.
fn failing(r: &ProbeReport) -> bool {
    r.installed && r.message.is_some() && r.authenticated.is_none() && r.capabilities.is_none()
}

/// Restores the working directory, even when the test fails.
struct Restore(std::path::PathBuf);

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn probes_run_the_program_from_the_named_directory() {
    let d = driver();
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let server = root.path().join("server");
    write_exe(&project.join("bin/driver"), &wrapper(""));
    write_exe(&project.join("bin/exits"), "#!/bin/sh\nexit 3\n");
    write_exe(
        &server.join("bin/driver"),
        &wrapper("touch \"$(pwd -P)/decoy-ran\""),
    );
    let _restore = Restore(std::env::current_dir().unwrap());
    std::env::set_current_dir(&server).unwrap();
    let project_real = project.canonicalize().unwrap();
    let server_real = server.canonicalize().unwrap();
    let project_str = project.to_str().unwrap();

    // A relative command with a directory: the project's program, started
    // there, and the directory passed through to the driver.
    for command in ["./bin/driver", "bin/driver"] {
        let r = d.probe(&params(json!([command]), Some(&project))).await;
        assert!(r.installed, "{r:?}");
        assert_eq!(r.authenticated, Some(true), "{r:?}");
        assert_eq!(r.version.as_deref(), Some(project_real.to_str().unwrap()));
        assert_eq!(r.message, Some(format!("cwd: {project_str}")));
        assert!(!server.join("decoy-ran").exists(), "the decoy ran");
    }
    assert_eq!(d.running_processes(), 0, "a probe left a process running");

    // No directory: as before, the host's own working directory.
    let r = d.probe(&params(json!(["./bin/driver"]), None)).await;
    assert!(r.installed, "{r:?}");
    assert_eq!(r.version.as_deref(), Some(server_real.to_str().unwrap()));
    assert_eq!(r.message.as_deref(), Some("cwd: none"));
    std::fs::remove_file(server.join("decoy-ran")).unwrap();

    // A bare command with a directory is found on PATH and passed the
    // directory, but the process starts where it did before.
    let r = d
        .probe(&params(
            json!(["node", fixture(), "--probe-cwd"]),
            Some(&project),
        ))
        .await;
    assert_eq!(r.version.as_deref(), Some(server_real.to_str().unwrap()));
    assert_eq!(r.message, Some(format!("cwd: {project_str}")));

    // Started, then exited: failing, with the reason.
    let r = d
        .probe(&params(json!(["./bin/exits"]), Some(&project)))
        .await;
    assert!(failing(&r), "{r:?}");

    // Missing: not installed, relative to the directory or on PATH, and a
    // program only in the test's own directory is not found from there.
    write_exe(&server.join("only-here"), &wrapper(""));
    for command in [
        "./bin/missing",
        "agentcode-no-such-driver-xyz",
        "./only-here",
    ] {
        let r = d.probe(&params(json!([command]), Some(&project))).await;
        assert!(!r.installed, "{command}: {r:?}");
        assert!(r.message.is_some());
    }
    assert!(!server.join("decoy-ran").exists());
    assert_eq!(d.running_processes(), 0);
}
