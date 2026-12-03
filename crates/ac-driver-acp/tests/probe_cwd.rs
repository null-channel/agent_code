//! Probing starts the agent in the directory the server names: a relative
//! command runs the program from that directory, never a same-named decoy
//! in the server's (here: the test's) own working directory. Without a
//! directory the probe behaves as before. A program that starts and exits
//! is failing; a missing one is not installed.
//!
//! One test in its own binary: it changes the process's working directory.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use ac_driver_acp::AcpDriver;
use ac_driver_api::Driver;
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverProbeParams, ProbeReport};
use serde_json::{Map, Value, json};

/// Answers `initialize` with its working directory as its version and
/// `$1` as its name; refuses every other request.
const AGENT: &str = r#"#!/bin/sh
here=$(pwd -P)
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9][0-9]*\),.*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"%s","version":"%s"}}}\n' "$id" "$1" "$here" ;;
    *)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"not here"}}\n' "$id" ;;
  esac
done
"#;

/// The decoy: leaves a mark, then behaves like the agent.
const DECOY: &str = r#"#!/bin/sh
touch "$(pwd -P)/decoy-ran"
"#;

fn write_exe(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn params(command: Value, cwd: Option<&Path>) -> DriverProbeParams {
    let mut settings = Map::new();
    settings.insert("command".into(), command);
    DriverProbeParams {
        agent_id: AgentId::from("x"),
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
    write_exe(&project.join("bin/agent"), AGENT);
    write_exe(
        &project.join("bin/exits"),
        "#!/bin/sh\necho gone >&2\nexit 3\n",
    );
    write_exe(
        &server.join("bin/agent"),
        &format!("{DECOY}{}", AGENT.trim_start_matches("#!/bin/sh\n")),
    );
    let _restore = Restore(std::env::current_dir().unwrap());
    std::env::set_current_dir(&server).unwrap();
    let project_real = project.canonicalize().unwrap();
    let server_real = server.canonicalize().unwrap();
    let driver = AcpDriver::new();

    // A relative command with a directory: the project's program, run there.
    let r = driver
        .probe(&params(json!(["./bin/agent", "real"]), Some(&project)))
        .await;
    assert!(r.installed, "{r:?}");
    assert!(r.capabilities.is_some(), "{r:?}");
    assert_eq!(r.version.as_deref(), Some(project_real.to_str().unwrap()));
    assert!(!server.join("decoy-ran").exists(), "the decoy ran");
    // The same without `./`.
    let r = driver
        .probe(&params(json!(["bin/agent"]), Some(&project)))
        .await;
    assert_eq!(r.version.as_deref(), Some(project_real.to_str().unwrap()));
    assert!(!server.join("decoy-ran").exists(), "the decoy ran");

    // No directory: as before, the driver's own working directory.
    let r = driver.probe(&params(json!(["./bin/agent"]), None)).await;
    assert!(r.installed, "{r:?}");
    assert_eq!(r.version.as_deref(), Some(server_real.to_str().unwrap()));
    std::fs::remove_file(server.join("decoy-ran")).unwrap();

    // Started, then exited: failing, with the reason.
    let r = driver
        .probe(&params(json!(["./bin/exits"]), Some(&project)))
        .await;
    assert!(failing(&r), "{r:?}");
    assert!(r.message.as_deref().unwrap().contains("gone"), "{r:?}");

    // Missing: not installed, whether relative to the directory or on PATH,
    // and never found in the test's own directory.
    for command in [
        json!(["./bin/missing"]),
        json!(["agentcode-no-such-agent-xyz"]),
    ] {
        let r = driver.probe(&params(command, Some(&project))).await;
        assert!(!r.installed, "{r:?}");
        assert!(r.message.is_some());
    }
    // A program only in the test's directory is not found from the project.
    write_exe(&server.join("only-here"), AGENT);
    let r = driver
        .probe(&params(json!(["./only-here"]), Some(&project)))
        .await;
    assert!(!r.installed, "{r:?}");
    assert!(!server.join("decoy-ran").exists());

    // A relative directory would mean one in the test's own: refused, and
    // the decoy there never runs.
    let r = driver
        .probe(&params(json!(["./bin/agent"]), Some(Path::new("."))))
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
