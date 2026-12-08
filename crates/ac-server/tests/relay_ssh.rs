//! The SSH child, played by a script: the arguments it is given, and the
//! end of what it printed becoming the machine's `detail`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod relay_support;

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use ac_protocol::MachineId;
use ac_protocol::model::MachineStatus;
use ac_server::relay::SshConnector;
use ac_server::testing::TestServer;
use relay_support::wait_status;
use serde_json::json;

#[tokio::test]
async fn a_failing_ssh_leaves_its_last_words_in_the_detail() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fake-ssh");
    std::fs::write(
        &script,
        "#!/bin/sh\necho \"args: $*\" >&2\necho 'ssh: Could not resolve hostname nowhere' >&2\nexit 255\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let near = TestServer::builder()
        .maintenance_off()
        .machine_connector(Arc::new(SshConnector::with_program(&script)))
        .start()
        .await
        .unwrap();
    let mut c = near.client().await.unwrap();
    c.request("server/subscribe", json!({})).await.unwrap();
    let r = c
        .request("machine/add", json!({"ssh": {"host": "nowhere"}}))
        .await
        .unwrap();
    let mid: MachineId = serde_json::from_value(r["machine"]["id"].clone()).unwrap();
    let m = wait_status(&mut c, &mid, MachineStatus::Disconnected).await;
    let detail = m.detail.unwrap();
    assert!(
        detail.contains("args: -T -o BatchMode=yes -- nowhere agentcode connect --stdio"),
        "{detail}"
    );
    assert!(
        detail.ends_with("ssh: Could not resolve hostname nowhere"),
        "{detail}"
    );
    c.request("machine/remove", json!({"machine_id": mid}))
        .await
        .unwrap();
}
