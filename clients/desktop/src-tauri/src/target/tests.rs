use serde_json::json;

use super::*;

#[test]
fn targets_parse_from_the_web_view() {
    let local: Target = serde_json::from_value(json!({ "kind": "local" })).unwrap();
    assert_eq!(local, Target::Local {});
    let ssh: Target = serde_json::from_value(json!({ "kind": "ssh", "host": "me@lab" })).unwrap();
    assert_eq!(
        ssh,
        Target::Ssh {
            host: "me@lab".into()
        }
    );
    // Anything else is refused: no URLs, no extra fields.
    for bad in [
        json!({ "kind": "ws", "url": "ws://x" }),
        json!({ "kind": "ssh" }),
        json!({ "kind": "ssh", "host": "lab", "program": "sh" }),
        json!({ "kind": "local", "socket": "/tmp/x" }),
    ] {
        assert!(
            serde_json::from_value::<Target>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn ssh_hosts_are_checked() {
    for ok in ["lab", "me@lab.example", "lab-2", "[::1]", "devbox_alias"] {
        assert!(check_ssh_host(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "-oProxyCommand=sh",
        "lab host",
        "lab\n",
        "a\tb",
        "ssh://lab",
        "a/b",
    ] {
        assert!(check_ssh_host(bad).is_err(), "{bad:?}");
    }
    assert!(check_ssh_host(&"a".repeat(300)).is_err());
}

#[test]
fn the_ssh_log_tail_is_what_this_connection_added() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("ssh.log");
    std::fs::write(&log, "old: earlier failure\n").unwrap();
    let from = log_len(&log);
    assert_eq!(stderr_tail(&log, from), None);
    std::fs::write(
        &log,
        "old: earlier failure\nme@lab: Permission denied (publickey).\n\n",
    )
    .unwrap();
    assert_eq!(
        stderr_tail(&log, from).as_deref(),
        Some("me@lab: Permission denied (publickey).")
    );
    assert_eq!(log_len(&dir.path().join("missing")), 0);
}

#[tokio::test]
async fn a_bad_ssh_host_is_refused_before_anything_runs() {
    let dir = tempfile::tempdir().unwrap();
    let local = crate::local::LocalServer::from_env(None);
    let target = Target::Ssh {
        host: "-oProxyCommand=touch /tmp/x".into(),
    };
    let err = open(&target, &local, &dir.path().join("ssh.log"))
        .await
        .unwrap_err();
    assert!(matches!(err, OpenError::BadHost(_)), "{err:?}");
    assert!(!dir.path().join("ssh.log").exists());
}
