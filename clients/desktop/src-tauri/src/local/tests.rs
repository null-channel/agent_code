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
    let err = local.connect().await.unwrap_err().to_string();
    let want = format!("args: serve --detached --socket {}", socket.display());
    assert!(err.contains(&want), "{err}");
    assert_eq!(
        std::fs::metadata(&log).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
