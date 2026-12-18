//! Delegation uses the same parent and item lifecycle as the native driver.
mod common;

use ac_protocol::driver::DriverEvent;
use ac_protocol::model::{ItemBody, ItemStatus, ToolKind};
use common::{driver, open_params, open_with, text};

#[tokio::test]
async fn follows_children_through_activity_and_waits() {
    let (d, _) = driver();
    let mut s = open_with(&d, open_params()).await;
    assert!(s.s().capabilities().subagents);
    let events = s.turn(text("transcript: subagents")).await;
    let mut running = Vec::new();
    let mut done = Vec::new();
    let mut messages = Vec::new();
    for e in &events {
        match e {
            DriverEvent::ItemStarted(e)
                if matches!(&e.item.body,
                ItemBody::ToolCall(t) if t.tool.kind == ToolKind::Subagent) =>
            {
                running.push(&e.item.id)
            }
            DriverEvent::ItemCompleted(e) => match &e.item.body {
                ItemBody::ToolCall(t) if t.tool.kind == ToolKind::Subagent => {
                    if t.input.as_ref().is_some_and(|v| v["thread"] == "one") {
                        assert_eq!(
                            t.input,
                            Some(
                                serde_json::json!({"thread":"one","agent":"/root/scout","prompt":"Read tests","model":"m","reasoningEffort":"high"})
                            )
                        );
                    }
                    done.push((&e.item.id, &e.item.status, t.tool.title.as_deref()));
                }
                ItemBody::AgentMessage(m) => {
                    messages.push((e.item.parent_id.as_ref(), m.text.as_str()))
                }
                _ => {}
            },
            _ => {}
        }
    }
    assert_eq!(running.len(), 3);
    assert_eq!(
        done,
        [
            (
                running[0],
                &ItemStatus::Completed,
                Some("/root/scout: Read tests")
            ),
            (running[1], &ItemStatus::Failed, Some("/root/editor: two")),
            (
                running[2],
                &ItemStatus::Cancelled,
                Some("/root/helper: three")
            ),
        ]
    );
    assert_eq!(
        messages,
        [
            (Some(running[0]), "Tests passed"),
            (Some(running[1]), "Missing path")
        ]
    );
    assert!(s.finish().await.is_empty());
}

#[tokio::test]
async fn a_failed_spawn_and_an_unfinished_child_are_not_successes() {
    let (d, _) = driver();
    let mut s = open_with(&d, open_params()).await;
    let events = s.turn(text("transcript: subagents_unfinished")).await;
    let outcomes: Vec<_> = events
        .iter()
        .filter_map(|event| {
            let DriverEvent::ItemCompleted(e) = event else {
                return None;
            };
            let ItemBody::ToolCall(t) = &e.item.body else {
                return None;
            };
            (t.tool.kind == ToolKind::Subagent).then_some((&e.item.status, t.content.len()))
        })
        .collect();
    assert_eq!(
        outcomes,
        [(&ItemStatus::Failed, 0), (&ItemStatus::Cancelled, 1)]
    );
    assert!(s.finish().await.is_empty());
}
