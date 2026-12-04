use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// Answers with the states given, in order (the last one again after that),
/// and records how it was asked.
struct FakeStopper {
    states: Vec<Result<StopOutcome, String>>,
    asked: Arc<Mutex<Vec<bool>>>,
    calls: AtomicUsize,
}

impl FakeStopper {
    fn new(states: Vec<Result<StopOutcome, String>>) -> (Arc<Self>, Arc<Mutex<Vec<bool>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let stopper = Arc::new(Self {
            states,
            asked: Arc::clone(&asked),
            calls: AtomicUsize::new(0),
        });
        (stopper, asked)
    }
}

impl Stopper for FakeStopper {
    fn stop_older(&self, only_idle: bool) -> BoxFuture<'static, Result<StopOutcome, String>> {
        self.asked.lock().unwrap().push(only_idle);
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        let answer = self.states[n.min(self.states.len() - 1)].clone();
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            answer
        })
    }
}

fn outcome(state: &str, busy: usize) -> Result<StopOutcome, String> {
    Ok(StopOutcome {
        state: state.to_owned(),
        busy,
    })
}

#[tokio::test]
async fn an_idle_older_server_is_replaced_once_and_nothing_is_left_to_say() {
    let (stopper, asked) = FakeStopper::new(vec![outcome("stopped", 0)]);
    let older = Arc::new(OlderServer::new(stopper));
    // Two links opening at once ask once between them.
    let (a, b) = (Arc::clone(&older), Arc::clone(&older));
    tokio::join!(a.replace_once(), b.replace_once());
    older.replace_once().await;
    assert_eq!(
        *asked.lock().unwrap(),
        vec![true],
        "asked once, only when idle"
    );
    assert_eq!(older.outdated(), None);
}

#[tokio::test]
async fn a_busy_older_server_is_left_and_remembered_until_it_is_restarted() {
    let (stopper, asked) = FakeStopper::new(vec![outcome("busy", 2), outcome("stopped", 2)]);
    let older = OlderServer::new(stopper);
    older.replace_once().await;
    assert_eq!(older.outdated(), Some(Outdated { busy: 2 }));
    // The person asks: it is stopped whatever is running.
    assert_eq!(older.restart().await, Ok(None));
    assert_eq!(older.outdated(), None);
    assert_eq!(*asked.lock().unwrap(), vec![true, false]);
}

#[tokio::test]
async fn a_current_server_or_none_at_all_is_nothing_to_say() {
    for state in ["current", "not_running", "unknown"] {
        let (stopper, _) = FakeStopper::new(vec![outcome(state, 0)]);
        let older = OlderServer::new(stopper);
        older.replace_once().await;
        assert_eq!(older.outdated(), None, "{state}");
    }
}

#[tokio::test]
async fn a_failure_is_not_fatal_and_a_failed_restart_keeps_the_notice() {
    let (stopper, _) = FakeStopper::new(vec![Err("no such command".to_owned())]);
    let older = OlderServer::new(stopper);
    older.replace_once().await;
    assert_eq!(older.outdated(), None);

    let (stopper, _) =
        FakeStopper::new(vec![outcome("busy", 1), Err("it did not stop".to_owned())]);
    let older = OlderServer::new(stopper);
    older.replace_once().await;
    assert_eq!(older.restart().await, Err("it did not stop".to_owned()));
    assert_eq!(older.outdated(), Some(Outdated { busy: 1 }));
}

/// A stand-in program that records its arguments and prints `answer`.
fn program(dir: &std::path::Path, answer: &str, status: i32) -> PathBuf {
    let path = dir.join("agentcode");
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> '{}'\nprintf '%s' '{answer}'\nexit {status}\n",
        dir.join("args").display()
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[tokio::test]
async fn the_program_is_asked_with_the_socket_and_never_to_start_a_server() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agentcode.sock");
    let stopper = BinaryStopper {
        binary: Some(program(
            dir.path(),
            r#"{"state":"busy","stopped":false,"busy":3}"#,
            0,
        )),
        socket: socket.clone(),
    };
    assert_eq!(stopper.stop_older(true).await, outcome("busy", 3));
    assert_eq!(
        stopper.stop_older(false).await,
        outcome("busy", 3),
        "what the program prints is passed on"
    );
    let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
    let sock = socket.display();
    assert_eq!(
        args,
        format!(
            "stop --json --no-start --if-older --socket {sock} --if-idle\n\
             stop --json --no-start --if-older --socket {sock}\n"
        )
    );
}

#[tokio::test]
async fn a_program_that_fails_or_is_missing_is_an_error_with_what_it_said() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode");
    std::fs::write(
        &path,
        "#!/bin/sh\necho 'unrecognized subcommand' >&2\nexit 2\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let stopper = BinaryStopper {
        binary: Some(path),
        socket: dir.path().join("s"),
    };
    let err = stopper.stop_older(true).await.unwrap_err();
    assert!(err.contains("unrecognized subcommand"), "{err}");

    let none = BinaryStopper {
        binary: None,
        socket: dir.path().join("s"),
    };
    assert!(none.stop_older(true).await.is_err());
}
