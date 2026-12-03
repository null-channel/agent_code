//! Child-process, reader/writer and in-memory transports.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_net::{PeerInfo, RecvError, TransportKind, connect_command, from_io, memory_pair};
use common::*;
use futures::{SinkExt, StreamExt};
use tokio::process::Command;

fn sh(script: &str) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(script);
    cmd
}

#[tokio::test]
async fn child_process_round_trip_through_cat() {
    let conn = connect_command(sh("exec cat")).unwrap();
    assert_eq!(conn.peer().transport, TransportKind::ChildProcess);
    assert!(!conn.peer().trusted_local);
    let (_, mut rx, mut tx) = conn.split();
    let messages = standard_messages();
    let to_send = messages.clone();
    // Write and read concurrently: a 16 MiB echo does not fit in a pipe.
    let writer = tokio::spawn(async move {
        for m in to_send {
            tx.send(m).await.unwrap();
        }
        // Closing our side closes cat's stdin; cat exits 0.
        tx.close().await.unwrap();
    });
    for m in &messages {
        let got = tokio::time::timeout(Duration::from_secs(20), rx.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(&got, m);
    }
    writer.await.unwrap();
    assert!(rx.next().await.is_none(), "clean exit ends the stream");
}

#[tokio::test]
async fn child_exit_is_reported() {
    let mut conn = connect_command(sh(
        r#"read line; printf '{"jsonrpc":"2.0","method":"bye"}\n'; exit 3"#,
    ))
    .unwrap();
    conn.send(request(1, "hello")).await.unwrap();
    assert_eq!(next_ok(&mut conn).await.method(), Some("bye"));
    match next(&mut conn).await {
        Some(Err(e @ RecvError::ChildExited(status))) => {
            assert_eq!(status.code(), Some(3));
            assert!(e.is_fatal());
        }
        other => panic!("expected ChildExited, got {other:?}"),
    }
    assert!(next(&mut conn).await.is_none());
    // Sending to a dead child fails rather than hanging.
    let mut failed = false;
    for _ in 0..10 {
        if conn.send(request(2, "late")).await.is_err() {
            failed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(failed, "writes to an exited child must fail");
}

#[tokio::test]
async fn missing_program_is_a_spawn_error() {
    let err = connect_command(Command::new("/nonexistent/agentcode-test-binary")).unwrap_err();
    assert!(matches!(err, ac_net::ConnectError::Spawn { .. }), "{err:?}");
}

#[tokio::test]
async fn memory_pair_round_trip_and_half_close() {
    let (mut a, mut b) = memory_pair();
    assert_eq!(a.peer().transport, TransportKind::Memory);
    round_trip(&mut a, &mut b, &[request(1, "x"), multibyte(10)]).await;
    a.close().await.unwrap();
    assert!(next(&mut b).await.is_none());
    b.send(request(2, "after-close")).await.unwrap();
    assert_eq!(next_ok(&mut a).await.method(), Some("after-close"));
}

#[tokio::test]
async fn reader_writer_pair_wraps_any_pipe() {
    // Two pipes, as an editor and the bridge would have.
    let (editor_out, bridge_in) = tokio::io::duplex(1024);
    let (bridge_out, editor_in) = tokio::io::duplex(1024);
    let mut bridge = from_io(bridge_in, bridge_out, PeerInfo::stdio());
    let mut editor = from_io(editor_in, editor_out, PeerInfo::stdio());
    assert_eq!(bridge.peer().transport, TransportKind::Stdio);
    assert!(bridge.peer().trusted_local);
    // Small buffers force large messages through in pieces.
    round_trip(
        &mut editor,
        &mut bridge,
        &[multibyte(5_000), request(3, "y")],
    )
    .await;
}

/// Whether `pid` is gone (or a zombie waiting to be reaped). Reads Linux's
/// `/proc`; where there is none it always says yes.
fn process_gone(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit_once(')')
            .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z')),
        Err(_) => true,
    }
}

/// Waits until `pidfile` holds a pid and returns it.
async fn read_pid(pidfile: &std::path::Path) -> u32 {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(pidfile)
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no pid written to {}", pidfile.display());
}

async fn assert_gone_soon(pid: u32) {
    for _ in 0..300 {
        if process_gone(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("process {pid} is still running");
}

/// A background process that keeps stdout open does not keep the stream
/// alive: the exit is reported promptly and the helper is stopped.
#[tokio::test]
async fn child_exit_ends_the_stream_while_a_helper_holds_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("helper.pid");
    let script = format!(
        r#"sleep 60 & echo $! > '{}'; printf '{{"jsonrpc":"2.0","method":"bye"}}\n'; exit 3"#,
        pidfile.display()
    );
    let mut conn = connect_command(sh(&script)).unwrap();
    let started = std::time::Instant::now();
    assert_eq!(next_ok(&mut conn).await.method(), Some("bye"));
    match next(&mut conn).await {
        Some(Err(RecvError::ChildExited(status))) => assert_eq!(status.code(), Some(3)),
        other => panic!("expected ChildExited, got {other:?}"),
    }
    assert!(next(&mut conn).await.is_none());
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "took {:?}",
        started.elapsed()
    );
    assert_gone_soon(read_pid(&pidfile).await).await;
}

#[tokio::test]
async fn clean_exit_with_a_helper_ends_the_stream() {
    let mut conn = connect_command(sh("sleep 60 & exit 0")).unwrap();
    let end = tokio::time::timeout(Duration::from_secs(3), conn.recv())
        .await
        .expect("the stream did not end");
    assert!(end.is_none(), "{end:?}");
}

/// Dropping the connection stops the child and everything in its group.
#[tokio::test]
async fn dropping_the_connection_stops_the_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("helper.pid");
    let script = format!("sleep 60 & echo $! > '{}'; exec cat", pidfile.display());
    let mut conn = connect_command(sh(&script)).unwrap();
    // cat is running: an echo comes back.
    conn.send(request(1, "echo")).await.unwrap();
    assert_eq!(next_ok(&mut conn).await.method(), Some("echo"));
    let helper = read_pid(&pidfile).await;
    assert!(!process_gone(helper));
    drop(conn);
    assert_gone_soon(helper).await;
}

/// A child that ignores the end of its stdin is stopped after the close
/// grace period, and the stream reports how it ended.
#[tokio::test]
async fn closing_stops_a_child_that_does_not_exit() {
    let mut conn = connect_command(sh("exec sleep 60")).unwrap();
    conn.close().await.unwrap();
    let item = tokio::time::timeout(Duration::from_secs(15), conn.recv())
        .await
        .expect("the child was not stopped after close");
    match item {
        Some(Err(RecvError::ChildExited(status))) => assert!(!status.success()),
        other => panic!("expected ChildExited, got {other:?}"),
    }
}
