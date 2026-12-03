//! `fs/*` and `terminal/*` served through the DriverHost, against a
//! temporary directory.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_driver_api::LocalHost;
use ac_protocol::driver::DriverEvent;
use ac_protocol::model::{ItemBody, ToolContent};
use common::{FakeConfig, FakeConnector, messages, open_params, open_with};
use serde_json::Value;

#[tokio::test]
async fn files_and_terminals_go_through_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let root_s = root.to_string_lossy().into_owned();
    let c = FakeConnector::new(FakeConfig::full());
    let host = Arc::new(LocalHost::new(&root).unwrap());
    let mut s = open_with(&c, open_params(&root_s), host).await;

    let events = s.turn(&format!("files {root_s}")).await;

    // The file was written in the workspace and read back by line range.
    assert_eq!(
        std::fs::read_to_string(root.join("notes/a.txt")).unwrap(),
        "one\ntwo\nthree\n"
    );
    let report: Value = serde_json::from_str(messages(&events).last().unwrap()).unwrap();
    assert_eq!(report["read"], "two\n");
    // A missing file is ACP's resource_not_found; a path outside the
    // workspace is invalid_params.
    assert_eq!(report["missing"], -32002);
    assert_eq!(report["outside"], -32602);
    assert_eq!(report["exit"], 0);
    assert_eq!(report["output"], "out\nmore\n");

    // Output reached the tool call while it ran (as deltas, or with the
    // exit status in a full update, depending on timing).
    let shown_live = events.iter().any(|e| match e {
        DriverEvent::ItemDelta(d) => d.channel == ac_protocol::model::DeltaChannel::Output,
        DriverEvent::ItemUpdated(u) => matches!(&u.patch.body, Some(ItemBody::ToolCall(t))
            if t.content.iter().any(|c| matches!(c, ToolContent::Terminal(t) if !t.output.is_empty()))),
        _ => false,
    });
    assert!(shown_live);

    // The tool call shows the terminal with its command and output.
    let tool = events
        .iter()
        .find_map(|e| match e {
            DriverEvent::ItemCompleted(c) => match &c.item.body {
                ItemBody::ToolCall(t) => Some(t.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("tool call");
    let ToolContent::Terminal(term) = &tool.content[0] else {
        panic!("expected a terminal block: {:?}", tool.content);
    };
    assert_eq!(term.command, "sh -c 'echo out; sleep 0.2; echo more'");
    assert_eq!(term.output, "out\nmore\n");
    assert_eq!(term.exit_code, Some(0));

    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
    assert!(c.problems().is_empty(), "{:#?}", c.problems());
}

#[tokio::test]
async fn a_host_that_refuses_is_an_error_for_the_agent_not_the_session() {
    let c = FakeConnector::new(FakeConfig::full());
    // NullHost refuses everything: the agent gets errors and goes on.
    let mut s = common::open(&c).await;
    let events = s.turn("files /tmp/nowhere").await;
    assert!(events.iter().all(|e| !matches!(e, DriverEvent::Fatal(_))));
    let errors = c
        .record
        .lock()
        .unwrap()
        .received
        .iter()
        .filter(|m| m["error"]["code"] == -32603)
        .count();
    // write, read, read, read and terminal/create were refused.
    assert_eq!(errors, 5);
    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
}
