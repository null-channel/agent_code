//! Probing starts the app-server in the directory the server names: a
//! relative command runs the program from that directory, never a
//! same-named decoy in the server's (here: the test's) own working
//! directory. Without a directory the probe behaves as before. A program
//! that starts and exits is failing; a missing one is not installed.
//!
//! One test in its own binary: it changes the process's working directory.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use ac_driver_api::Driver;
use ac_driver_codex::CodexDriver;
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverProbeParams, ProbeReport};
use serde_json::{Map, Value, json};

/// A fake app-server: answers `initialize` with its working directory as
/// its version, says it is signed in, lists no models.
const APP_SERVER: &str = r#"#!/bin/sh
here=$(pwd -P)
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/^{"id":\([0-9][0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"id":%s,"result":{"userAgent":"fake/%s","codexHome":"/tmp"}}\n' "$id" "$here" ;;
    *'"method":"account/read"'*)
      printf '{"id":%s,"result":{"account":{"type":"apiKey"},"requiresOpenaiAuth":true}}\n' "$id" ;;
    *'"method":"model/list"'*)
      printf '{"id":%s,"result":{"data":[]}}\n' "$id" ;;
    *)
      printf '{"id":%s,"error":{"code":-32601,"message":"not here"}}\n' "$id" ;;
  esac
done
"#;

fn write_exe(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn params(command: Value, cwd: Option<&Path>) -> DriverProbeParams {
    let mut settings = Map::new();
    settings.insert("command".into(), command);
    settings.insert("args".into(), json!([]));
    DriverProbeParams {
        agent_id: AgentId::from("codex"),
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

#[tokio::test]
async fn probes_run_the_program_from_the_named_directory() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let server = root.path().join("server");
    write_exe(&project.join("bin/codex"), APP_SERVER);
    write_exe(&project.join("bin/exits"), "#!/bin/sh\nexit 3\n");
    write_exe(
        &server.join("bin/codex"),
        &APP_SERVER.replace("here=$(pwd -P)", "here=$(pwd -P); touch decoy-ran"),
    );
    let _restore = Restore(std::env::current_dir().unwrap());
    std::env::set_current_dir(&server).unwrap();
    let project_real = project.canonicalize().unwrap();
    let server_real = server.canonicalize().unwrap();
    let driver = CodexDriver::new();

    // A relative command with a directory: the project's program, run there.
    for command in ["./bin/codex", "bin/codex"] {
        let r = driver.probe(&params(json!(command), Some(&project))).await;
        assert!(r.installed, "{r:?}");
        assert_eq!(r.authenticated, Some(true), "{r:?}");
        assert_eq!(r.version.as_deref(), Some(project_real.to_str().unwrap()));
        assert!(!server.join("decoy-ran").exists(), "the decoy ran");
    }

    // No directory: as before, the driver's own working directory.
    let r = driver.probe(&params(json!("./bin/codex"), None)).await;
    assert!(r.installed, "{r:?}");
    assert_eq!(r.version.as_deref(), Some(server_real.to_str().unwrap()));
    std::fs::remove_file(server.join("decoy-ran")).unwrap();

    // Started, then exited: failing, with the reason.
    let r = driver
        .probe(&params(json!("./bin/exits"), Some(&project)))
        .await;
    assert!(failing(&r), "{r:?}");

    // Missing: not installed, relative to the directory or on PATH, and a
    // program only in the test's own directory is not found from there.
    write_exe(&server.join("only-here"), APP_SERVER);
    for command in [
        "./bin/missing",
        "agentcode-no-such-codex-xyz",
        "./only-here",
    ] {
        let r = driver.probe(&params(json!(command), Some(&project))).await;
        assert!(!r.installed, "{command}: {r:?}");
        assert!(r.message.is_some());
    }
    // Present but not runnable: could not be started, so not installed.
    std::fs::write(project.join("bin/not-runnable"), "x").unwrap();
    let r = driver
        .probe(&params(json!("./bin/not-runnable"), Some(&project)))
        .await;
    assert!(!r.installed, "{r:?}");
    assert!(!server.join("decoy-ran").exists());

    // A relative directory would mean one in the test's own: refused, and
    // the decoy there never runs.
    let r = driver
        .probe(&params(json!("./bin/codex"), Some(Path::new("."))))
        .await;
    assert!(!r.installed, "{r:?}");
    assert!(
        r.message
            .as_deref()
            .unwrap()
            .contains("not an absolute path"),
        "{r:?}"
    );
    assert!(!server.join("decoy-ran").exists(), "the decoy ran");
}
