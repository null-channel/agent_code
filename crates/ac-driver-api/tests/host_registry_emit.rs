//! `LocalHost`, `NullHost`, the registry and the event emitter.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use ac_driver_api::{
    DriverHost, DriverRegistry, EmitError, EventEmitter, HostError, LocalHost, MOCK_KIND,
    MockDriver, NullHost, RegistryError, TerminalSpec,
};
use ac_protocol::driver::{DriverEvent, DriverItem, ReadyEvent};
use ac_protocol::model::{
    AgentMessageItem, DeltaChannel, ItemBody, ItemStatus, StopReason, UserMessageItem,
};
use tokio::sync::mpsc;

#[tokio::test]
async fn local_host_reads_and_writes_inside_its_root() {
    let dir = tempfile::tempdir().unwrap();
    let host = LocalHost::new(dir.path()).unwrap();
    host.write_text_file("a/b.txt", "one\ntwo\nthree\n")
        .await
        .unwrap();
    assert_eq!(
        host.read_text_file("a/b.txt", None, None).await.unwrap(),
        "one\ntwo\nthree\n"
    );
    assert_eq!(
        host.read_text_file("./a/../a/b.txt", Some(2), Some(1))
            .await
            .unwrap(),
        "two\n"
    );
    let abs = dir.path().join("a/b.txt");
    assert!(
        host.read_text_file(abs.to_str().unwrap(), None, None)
            .await
            .is_ok()
    );
    assert!(matches!(
        host.read_text_file("missing.txt", None, None).await,
        Err(HostError::NotFound { .. })
    ));
    assert!(matches!(
        host.read_text_file("../escape.txt", None, None).await,
        Err(HostError::OutsideWorkspace { .. })
    ));
    assert!(matches!(
        host.write_text_file("/etc/agentcode-test", "x").await,
        Err(HostError::OutsideWorkspace { .. })
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn local_host_refuses_symlinks_out_of_the_root() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "s").unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
    let host = LocalHost::new(dir.path()).unwrap();
    assert!(matches!(
        host.read_text_file("link/secret", None, None).await,
        Err(HostError::OutsideWorkspace { .. })
    ));
    assert!(matches!(
        host.write_text_file("link/new", "x").await,
        Err(HostError::OutsideWorkspace { .. })
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn local_host_runs_terminals() {
    let dir = tempfile::tempdir().unwrap();
    let host = LocalHost::new(dir.path()).unwrap();
    let id = host
        .create_terminal(TerminalSpec {
            command: "sh".into(),
            args: vec!["-c".into(), "echo out; echo err >&2; pwd; exit 3".into()],
            ..TerminalSpec::default()
        })
        .await
        .unwrap();
    let exit = host.wait_for_terminal_exit(&id).await.unwrap();
    assert_eq!(exit.exit_code, Some(3));
    let out = host.terminal_output(&id).await.unwrap();
    assert!(out.output.contains("out\n") && out.output.contains("err\n"));
    assert!(
        out.output
            .contains(dir.path().canonicalize().unwrap().to_str().unwrap())
    );
    assert_eq!(out.exit, Some(exit));
    host.release_terminal(&id).await.unwrap();
    assert!(matches!(
        host.terminal_output(&id).await,
        Err(HostError::UnknownTerminal { .. })
    ));

    // Killed.
    let id = host
        .create_terminal(TerminalSpec {
            command: "sleep".into(),
            args: vec!["30".into()],
            ..TerminalSpec::default()
        })
        .await
        .unwrap();
    assert!(host.terminal_output(&id).await.unwrap().exit.is_none());
    host.kill_terminal(&id).await.unwrap();
    let exit = host.wait_for_terminal_exit(&id).await.unwrap();
    assert_eq!(exit.signal.as_deref(), Some("SIGKILL"));
    host.release_terminal(&id).await.unwrap();

    // Output limit keeps the tail.
    let id = host
        .create_terminal(TerminalSpec {
            command: "sh".into(),
            args: vec!["-c".into(), "printf 0123456789".into()],
            output_byte_limit: Some(4),
            ..TerminalSpec::default()
        })
        .await
        .unwrap();
    host.wait_for_terminal_exit(&id).await.unwrap();
    let out = host.terminal_output(&id).await.unwrap();
    assert_eq!(out.output, "6789");
    assert!(out.truncated);
    host.release_terminal(&id).await.unwrap();

    // A command that does not exist.
    let r = host
        .create_terminal(TerminalSpec {
            command: "agentcode-no-such-program".into(),
            ..TerminalSpec::default()
        })
        .await;
    assert!(matches!(r, Err(HostError::Io { .. })));
}

#[tokio::test]
async fn null_host_refuses_everything() {
    let host = NullHost;
    assert!(matches!(
        host.read_text_file("a", None, None).await,
        Err(HostError::Refused { .. })
    ));
    assert!(matches!(
        host.create_terminal(TerminalSpec::default()).await,
        Err(HostError::Refused { .. })
    ));
}

#[test]
fn registry_resolves_configured_kinds() {
    let mut reg = DriverRegistry::new();
    reg.register(Arc::new(MockDriver::new())).unwrap();
    assert!(matches!(
        reg.register(Arc::new(MockDriver::new())),
        Err(RegistryError::Duplicate { .. })
    ));
    reg.register_as("mock-two", Arc::new(MockDriver::new()))
        .unwrap();
    let kind = String::from(MOCK_KIND);
    assert_eq!(
        reg.resolve(&kind).unwrap().descriptor().kind.as_str(),
        MOCK_KIND
    );
    match reg.resolve("nope") {
        Err(RegistryError::Unknown { known, .. }) => {
            assert_eq!(known, vec!["mock".to_owned(), "mock-two".to_owned()]);
        }
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert_eq!(reg.kinds().count(), 2);
    assert_eq!(reg.descriptors().len(), 2);
}

fn message(id: &str) -> DriverItem {
    DriverItem {
        id: id.into(),
        parent_id: None,
        status: ItemStatus::InProgress,
        body: ItemBody::AgentMessage(AgentMessageItem {
            text: String::new(),
        }),
    }
}

#[tokio::test]
async fn emitter_refuses_invalid_sequences_and_completes_stragglers() {
    let (tx, mut rx) = mpsc::channel(64);
    let em = EventEmitter::new(tx);
    let ready = ReadyEvent {
        resume_token: None,
        config: Default::default(),
        capabilities: None,
    };
    assert!(matches!(
        em.turn_started("t").await,
        Err(EmitError::Invalid(_))
    ));
    em.ready(ready.clone()).await.unwrap();
    assert!(matches!(em.ready(ready).await, Err(EmitError::Invalid(_))));
    em.turn_started("t").await.unwrap();
    assert!(matches!(
        em.turn_started("u").await,
        Err(EmitError::Invalid(_))
    ));
    em.item_started(message("m")).await.unwrap();
    em.item_delta("m", DeltaChannel::Text, "hel").await.unwrap();
    em.item_delta("m", DeltaChannel::Text, "lo").await.unwrap();
    assert!(matches!(
        em.item_delta("m", DeltaChannel::Output, "x").await,
        Err(EmitError::Invalid(_))
    ));
    assert!(matches!(
        em.item_delta("ghost", DeltaChannel::Text, "x").await,
        Err(EmitError::Invalid(_))
    ));
    assert!(matches!(
        em.item_started(DriverItem {
            body: ItemBody::UserMessage(UserMessageItem { content: vec![] }),
            ..message("u")
        })
        .await,
        Err(EmitError::Invalid(_))
    ));
    assert!(matches!(
        em.item_started(message("m")).await,
        Err(EmitError::Invalid(_))
    ));
    em.turn_completed(StopReason::Interrupted, None, Some("ignored".into()))
        .await
        .unwrap();
    assert!(em.current_turn().await.is_none());
    em.fatal(ac_protocol::driver::DriverError::Crashed {
        message: "x".into(),
    })
    .await
    .unwrap();
    assert!(matches!(em.turn_started("v").await, Err(EmitError::Closed)));
    drop(em);

    let mut events = Vec::new();
    while let Some(e) = rx.recv().await {
        events.push(e);
    }
    // ready, turn_started, item_started, 2 deltas, cancelled completion with
    // the accumulated text, turn_completed (no error), fatal.
    assert_eq!(events.len(), 8, "{events:#?}");
    match &events[5] {
        DriverEvent::ItemCompleted(c) => {
            assert_eq!(c.item.status, ItemStatus::Cancelled);
            assert_eq!(
                c.item.body,
                ItemBody::AgentMessage(AgentMessageItem {
                    text: "hello".into()
                })
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(&events[6], DriverEvent::TurnCompleted(t) if t.error.is_none()));
    assert!(ac_driver_api::conformance::check_events(&events, None).is_empty());
}
