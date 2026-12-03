//! Permission and elicitation round trips.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;

use ac_protocol::driver::{DriverErrorCode, DriverEvent, DriverRequest, Resolution};
use ac_protocol::model::{
    Answer, AnswersResolution, DeclinedResolution, ItemBody, ItemStatus, OptionResolution,
    PermissionOptionKind, RequestBody, StopReason, ToolKind,
};
use common::{FakeConfig, FakeConnector, messages, open};

fn is_request(e: &DriverEvent) -> bool {
    matches!(e, DriverEvent::RequestOpened(_))
}

fn request_of(events: &[DriverEvent]) -> DriverRequest {
    match events.last() {
        Some(DriverEvent::RequestOpened(r)) => r.request.clone(),
        other => panic!("expected a request, got {other:?}"),
    }
}

fn completed_tool(events: &[DriverEvent]) -> (ItemStatus, ac_protocol::model::ToolCallItem) {
    events
        .iter()
        .find_map(|e| match e {
            DriverEvent::ItemCompleted(c) => match &c.item.body {
                ItemBody::ToolCall(t) => Some((c.item.status.clone(), t.clone())),
                _ => None,
            },
            _ => None,
        })
        .expect("a completed tool call")
}

#[tokio::test]
async fn permission_is_allowed_denied_and_checked() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;

    // Allowed.
    s.start("permission").await;
    let before = s.until(is_request).await;
    let tool_item = before
        .iter()
        .find_map(|e| match e {
            DriverEvent::ItemStarted(i) => Some(i.item.clone()),
            _ => None,
        })
        .expect("the tool call started first");
    let req = request_of(&before);
    assert_eq!(req.item_id.as_deref(), Some(tool_item.id.as_str()));
    let RequestBody::Permission(p) = &req.body else {
        panic!("not a permission request");
    };
    assert_eq!(p.permission.title, "Run ls");
    let kinds: Vec<_> = p
        .permission
        .options
        .iter()
        .map(|o| (o.id.as_str(), o.kind.clone()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("yes", PermissionOptionKind::AllowOnce),
            ("always", PermissionOptionKind::AllowAlways),
            ("no", PermissionOptionKind::Deny),
        ]
    );
    let bad = s
        .s()
        .resolve_request(
            &req.id,
            Resolution::Option(OptionResolution {
                option_id: "maybe".into(),
                note: None,
            }),
        )
        .await;
    assert_eq!(bad.unwrap_err().code(), DriverErrorCode::InvalidParams);
    let wrong_kind = s
        .s()
        .resolve_request(&req.id, Resolution::Answers(AnswersResolution::default()))
        .await;
    assert_eq!(
        wrong_kind.unwrap_err().code(),
        DriverErrorCode::InvalidParams
    );
    s.resolve(
        &req.id,
        Resolution::Option(OptionResolution {
            option_id: "always".into(),
            note: None,
        }),
    )
    .await;
    let rest = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert_eq!(messages(&rest), vec!["allowed:always"]);
    let (status, tool) = completed_tool(&rest);
    assert_eq!(status, ItemStatus::Completed);
    assert_eq!(tool.tool.kind, ToolKind::Execute);
    assert_eq!(tool.input, Some(serde_json::json!({"command": "ls"})));
    let again = s
        .s()
        .resolve_request(&req.id, Resolution::Declined(DeclinedResolution::default()))
        .await;
    assert_eq!(again.unwrap_err().code(), DriverErrorCode::NotFound);

    // Declined picks the agent's reject option.
    s.start("permission").await;
    let req = request_of(&s.until(is_request).await);
    s.resolve(
        &req.id,
        Resolution::Declined(DeclinedResolution {
            note: Some("no".into()),
        }),
    )
    .await;
    let rest = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert_eq!(messages(&rest), vec!["denied"]);
    assert_eq!(completed_tool(&rest).0, ItemStatus::Failed);

    // Interrupted while waiting: withdrawn, the agent hears `cancelled`.
    s.start("permission").await;
    let req = request_of(&s.until(is_request).await);
    s.s().interrupt().await.unwrap();
    let rest = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert!(
        rest.iter()
            .any(|e| matches!(e, DriverEvent::RequestWithdrawn(w) if w.request_id == req.id))
    );
    match rest.last() {
        Some(DriverEvent::TurnCompleted(t)) => assert_eq!(t.stop_reason, StopReason::Interrupted),
        other => panic!("{other:?}"),
    }
    assert_eq!(c.received("session/cancel").len(), 1);

    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
    assert!(c.problems().is_empty(), "{:#?}", c.problems());
}

#[tokio::test]
async fn elicitation_is_answered_declined_and_cancelled() {
    let c = FakeConnector::new(FakeConfig::full());
    let mut s = open(&c).await;

    s.start("question").await;
    let req = request_of(&s.until(is_request).await);
    let RequestBody::Question(q) = &req.body else {
        panic!("not a question");
    };
    let ids: Vec<_> = q.question.questions.iter().map(|q| q.id.as_str()).collect();
    assert_eq!(ids, vec!["branch", "note"]);
    assert!(q.question.questions[0].text.starts_with("Pick a branch"));
    let answers: BTreeMap<String, Answer> = [
        (
            "branch".to_owned(),
            Answer {
                option_ids: vec!["dev".into()],
                text: None,
            },
        ),
        (
            "note".to_owned(),
            Answer {
                option_ids: vec![],
                text: Some("thanks".into()),
            },
        ),
    ]
    .into_iter()
    .collect();
    s.resolve(&req.id, Resolution::Answers(AnswersResolution { answers }))
        .await;
    let rest = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert_eq!(
        messages(&rest),
        vec![r#"accepted:{"branch":"dev","note":"thanks"}"#]
    );

    s.start("question").await;
    let req = request_of(&s.until(is_request).await);
    s.resolve(&req.id, Resolution::Declined(DeclinedResolution::default()))
        .await;
    let rest = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert_eq!(messages(&rest), vec!["declined"]);

    s.start("question").await;
    s.until(is_request).await;
    s.s().interrupt().await.unwrap();
    let rest = s
        .until(|e| matches!(e, DriverEvent::TurnCompleted(_)))
        .await;
    assert!(
        rest.iter()
            .any(|e| matches!(e, DriverEvent::RequestWithdrawn(_)))
    );
    let cancels = c
        .record
        .lock()
        .unwrap()
        .received
        .iter()
        .filter(|m| m["result"]["action"] == "cancel")
        .count();
    assert_eq!(cancels, 1);

    let violations = s.finish().await;
    assert!(violations.is_empty(), "{violations:#?}");
    assert!(c.problems().is_empty(), "{:#?}", c.problems());
}
