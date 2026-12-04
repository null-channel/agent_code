//! The real process launcher against a fake app-server written in `sh`
//! that starts a long-lived grandchild inheriting its stdout: dropping the
//! session stops both, and an app-server that exits while the grandchild
//! lives still ends the session with one prompt `fatal`.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ac_driver_api::{Driver, DriverSession, NullHost};
use ac_driver_codex::CodexDriver;
use ac_protocol::AgentId;
use ac_protocol::driver::{DriverError, DriverEvent, OpenParams};
use nix::sys::signal::{Signal, kill, killpg};
use nix::unistd::Pid;
use serde_json::json;
use tokio::sync::mpsc;

/// Answers `initialize` and `thread/start` (by request id; ids lead every
/// request line), refuses everything else. With `$1 = exit` it exits right
/// after answering `thread/start`. Writes its own pid and the grandchild's
/// into `$2`.
const FAKE: &str = r#"
mode="$1"; dir="$2"
sleep 300 &
echo $! > "$dir/grandchild.tmp" && mv "$dir/grandchild.tmp" "$dir/grandchild"
echo $$ > "$dir/harness.tmp" && mv "$dir/harness.tmp" "$dir/harness"
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/^{"id":\([0-9][0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"id":%s,"result":{"userAgent":"agentcode/0.173.0 (test)","codexHome":"/tmp"}}\n' "$id" ;;
    *'"method":"thread/start"'*)
      printf '{"id":%s,"result":{"thread":{"id":"t1"}}}\n' "$id"
      [ "$mode" = exit ] && exit 0 ;;
    *)
      printf '{"id":%s,"error":{"code":-32601,"message":"not here"}}\n' "$id" ;;
  esac
done
"#;

/// Kills whatever a test started, even when it fails.
struct Cleanup {
    dir: PathBuf,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        for name in ["harness", "grandchild"] {
            if let Some(pid) = read_pid(&self.dir, name) {
                if name == "harness" {
                    let _ = killpg(pid, Signal::SIGKILL);
                }
                let _ = kill(pid, Signal::SIGKILL);
            }
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn scratch(test: &str) -> Cleanup {
    let dir = std::env::temp_dir().join(format!("ac-driver-codex-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Cleanup { dir }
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
    panic!("the fake app-server never wrote its pids");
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

fn params(mode: &str, dir: &Path) -> OpenParams {
    let settings = json!({
        "command": ["sh", "-c", FAKE, "fake-codex", mode, dir.to_str().unwrap()],
        "args": [],
    });
    let settings = settings.as_object().cloned().unwrap();
    OpenParams {
        agent_id: AgentId::from("codex"),
        agent_settings: settings,
        cwd: std::env::temp_dir().to_string_lossy().into_owned(),
        resume: None,
        config: Default::default(),
        system_prompt: None,
        mcp_servers: vec![],
        project_trusted: false,
        // P2: tests of the driver naming a session (or not, when
        // a title is given) set this.
        title: None,
    }
}

async fn open(mode: &str, dir: &Path) -> (Box<dyn DriverSession>, mpsc::Receiver<DriverEvent>) {
    let (tx, mut rx) = mpsc::channel(64);
    let session = CodexDriver::new()
        .open(params(mode, dir), Arc::new(NullHost), tx)
        .await
        .expect("open");
    let ready = rx.recv().await.expect("ready");
    assert!(matches!(ready, DriverEvent::Ready(_)), "{ready:?}");
    (session, rx)
}

#[tokio::test]
async fn dropping_the_session_stops_the_app_server_and_its_children() {
    let c = scratch("drop");
    let (session, _rx) = open("stay", &c.dir).await;
    let (harness, grandchild) = pids(&c.dir).await;
    assert!(running(harness) && running(grandchild));

    drop(session);
    assert!(
        gone_within(harness, Duration::from_secs(5)).await,
        "the app-server outlived its session"
    );
    assert!(
        gone_within(grandchild, Duration::from_secs(5)).await,
        "the app-server's child outlived the session"
    );
}

#[tokio::test]
async fn an_app_server_that_exits_ends_the_session_even_while_its_child_holds_stdout() {
    let c = scratch("exit");
    let (session, mut rx) = open("exit", &c.dir).await;
    let (harness, grandchild) = pids(&c.dir).await;

    let started = Instant::now();
    let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("no fatal within 5 s")
        .expect("event");
    assert!(
        matches!(event, DriverEvent::Fatal(ref f) if matches!(f.error, DriverError::Crashed { .. })),
        "{event:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(gone_within(harness, Duration::from_secs(5)).await);
    assert!(
        gone_within(grandchild, Duration::from_secs(5)).await,
        "the app-server's child outlived it"
    );
    // Exactly one fatal, and nothing after it.
    assert!(
        tokio::time::timeout(Duration::from_millis(300), rx.recv())
            .await
            .map_or(true, |e| e.is_none()),
        "an event followed the fatal"
    );
    drop(session);
}
