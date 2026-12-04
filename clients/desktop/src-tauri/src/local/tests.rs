use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use futures::StreamExt;

use super::*;
use crate::test_support::*;

#[tokio::test]
async fn a_running_server_is_used_without_starting_one() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let _server = fake_server(&socket);
    let starter = Arc::new(FakeStarter::new(socket.clone()));
    let local = local_with(socket, dir.path().join("server.log"), starter.clone());
    let mut conn = local.connect().await.unwrap();
    assert!(conn.next().await.unwrap().is_ok()); // test/hello
    assert_eq!(starter.starts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn starts_a_server_when_none_runs_and_again_after_it_died() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let starter = Arc::new(FakeStarter::new(socket.clone()));
    let local = local_with(
        socket.clone(),
        dir.path().join("server.log"),
        starter.clone(),
    );

    let mut conn = local.connect().await.unwrap();
    assert!(conn.next().await.unwrap().is_ok());
    assert_eq!(starter.starts.load(Ordering::SeqCst), 1);
    // The lock file sits next to the socket, private.
    let lock = local.start_lock();
    assert_eq!(
        std::fs::metadata(&lock).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // The server dies: the connection ends, and the next connect starts a
    // new one (this is how the web view's reconnect brings it back).
    let mut s = starter.servers.lock().unwrap().pop().unwrap();
    s.stop_listening();
    s.kill_next().await;
    while let Some(item) = conn.next().await {
        if item.is_err() {
            break;
        }
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut again = local.connect().await.unwrap();
    assert!(again.next().await.unwrap().is_ok());
    assert_eq!(starter.starts.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_starters_at_once_start_one_server() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let mut fake = FakeStarter::new(socket.clone());
    fake.delay = Duration::from_millis(300);
    let starter = Arc::new(fake);
    let a = local_with(
        socket.clone(),
        dir.path().join("server.log"),
        starter.clone(),
    );
    let b = a.clone();
    let (ra, rb) = tokio::join!(a.connect(), b.connect());
    ra.unwrap();
    rb.unwrap();
    assert_eq!(starter.starts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_server_that_exits_during_start_is_reported_with_its_log() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let log = dir.path().join("server.log");
    std::fs::write(&log, "starting\nerror: the config is broken\n").unwrap();
    let mut fake = FakeStarter::new(socket.clone());
    fake.fail = true;
    let local = local_with(socket, log, Arc::new(fake));
    let err = local.connect().await.unwrap_err().to_string();
    assert!(err.contains("exited during start"), "{err}");
    assert!(err.contains("the config is broken"), "{err}");
}

#[tokio::test]
async fn a_server_that_never_listens_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let mut fake = FakeStarter::new(socket.clone());
    fake.delay = Duration::from_secs(60);
    let mut local = local_with(socket, dir.path().join("server.log"), Arc::new(fake));
    local.start_timeout = Duration::from_millis(200);
    let err = local.connect().await.unwrap_err();
    assert!(matches!(err, LocalError::Timeout(..)), "{err:?}");
}

#[tokio::test]
async fn without_a_binary_nothing_can_be_started() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = LocalServer::from_env(None);
    local.socket = socket_in(dir.path());
    // Not this machine's login shell: a test reads nobody's startup files.
    local.env = ShellEnv::own();
    let err = local.connect().await.unwrap_err();
    assert!(matches!(err, LocalError::NoBinary), "{err:?}");
}

#[tokio::test]
async fn the_binary_is_started_as_the_bridge_starts_it() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let log = dir.path().join("data").join("server.log");
    // A stand-in that records its arguments in the log and exits.
    let bin = dir.path().join("agentcode");
    std::fs::write(&bin, "#!/bin/sh\necho \"args: $*\"\nexit 3\n").unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let starter = Arc::new(BinaryStarter {
        binary: Some(bin),
        socket: socket.clone(),
        log: log.clone(),
    });
    let local = local_with(socket.clone(), log.clone(), starter);
    let err = loop {
        let err = local.connect().await.unwrap_err().to_string();
        // Another test's child may still hold the new script open for a moment.
        if !err.contains("Text file busy") {
            break err;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let want = format!("args: serve --detached --socket {}", socket.display());
    assert!(err.contains(&want), "{err}");
    assert_eq!(
        std::fs::metadata(&log).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

/// A stand-in `agentcode` that prints two variables to the log and exits.
fn printing_binary(dir: &std::path::Path) -> std::path::PathBuf {
    let bin = dir.join("agentcode");
    std::fs::write(
        &bin,
        "#!/bin/sh\necho \"path: [$PATH] from: [${FROM_SHELL-unset}] cargo: [${CARGO_PKG_NAME-unset}]\"\nexit 3\n",
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

/// Starts the stand-in and waits for it to exit. Started again when another
/// test's child still held the new script open for a moment.
async fn run_to_exit(starter: &BinaryStarter, env: &Resolved) {
    let mut started = loop {
        match starter.start(env) {
            Err(LocalError::Start(why)) if why.contains("Text file busy") => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            other => break other.unwrap(),
        }
    };
    while started.exited().is_none() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn the_server_is_started_with_the_login_shells_environment() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let log = dir.path().join("server.log");
    let starter = BinaryStarter {
        binary: Some(printing_binary(dir.path())),
        socket,
        log: log.clone(),
    };
    let env = Resolved::Shell(Arc::new(vec![
        ("PATH".into(), "/home/me/.local/bin:/usr/bin:/bin".into()),
        ("FROM_SHELL".into(), "yes".into()),
    ]));
    run_to_exit(&starter, &env).await;
    let text = std::fs::read_to_string(&log).unwrap();
    // The shell's environment in place of the app's, not on top of it: a
    // variable only this process has (cargo sets it for tests) is not there.
    assert_eq!(
        text.trim(),
        "path: [/home/me/.local/bin:/usr/bin:/bin] from: [yes] cargo: [unset]"
    );
}

#[tokio::test]
async fn without_the_shells_environment_the_apps_own_is_used_and_the_log_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_in(dir.path());
    let log = dir.path().join("server.log");
    let starter = BinaryStarter {
        binary: Some(printing_binary(dir.path())),
        socket,
        log: log.clone(),
    };
    let env = Resolved::Own {
        why: Some("/bin/zsh did not answer within 10s".into()),
    };
    run_to_exit(&starter, &env).await;
    let text = std::fs::read_to_string(&log).unwrap();
    // A start that was tried again wrote its note again: the last one counts.
    let (notes, printed) = text.trim_end().rsplit_once('\n').unwrap();
    let note = notes.lines().last().unwrap();
    assert!(
        note.contains("not your login shell's: /bin/zsh did not answer within 10s"),
        "{text}"
    );
    let own_path = std::env::var("PATH").unwrap();
    assert!(
        printed.contains(&format!("path: [{own_path}] from: [unset]")),
        "{text}"
    );

    // Nothing went wrong (it was turned off): nothing to say.
    std::fs::remove_file(&log).unwrap();
    run_to_exit(&starter, &Resolved::Own { why: None }).await;
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.starts_with("path: ["), "{text}");
}
