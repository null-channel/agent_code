use std::collections::BTreeMap;

use ac_protocol::model::{
    Answer, AnswersResolution, DeclinedResolution, OptionResolution, RequestBody, Resolution,
};
use pretty_assertions::assert_eq;
use serde_json::json;

use super::*;
use crate::wire::server::ServerRequest;

fn option(id: &str) -> Resolution {
    Resolution::Option(OptionResolution {
        option_id: id.into(),
        note: None,
    })
}

fn answers(pairs: &[(&str, Answer)]) -> Resolution {
    Resolution::Answers(AnswersResolution {
        answers: pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect::<BTreeMap<_, _>>(),
    })
}

#[test]
fn command_approval_options_map_to_decisions() {
    let req = ServerRequest::parse(
        "item/commandExecution/requestApproval",
        json!({"threadId": "t", "turnId": "u", "itemId": "c", "command": "rm -rf build",
               "startedAtMs": 1, "proposedExecpolicyAmendment": ["rm", "-rf"],
               "proposedNetworkPolicyAmendments": [{"host": "example.org", "action": "deny"}]}),
    );
    let (body, a) = open(&req, None).unwrap();
    let RequestBody::Permission(p) = body else {
        panic!("not a permission")
    };
    assert_eq!(p.permission.title, "Run `rm -rf build`");
    let ids: Vec<&str> = p.permission.options.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "accept",
            "accept_session",
            "accept_always",
            "network-0",
            "decline",
            "cancel"
        ]
    );
    assert_eq!(
        answer(&a, &option("accept")).unwrap(),
        json!({"decision": "accept"})
    );
    assert_eq!(
        answer(&a, &option("accept_always")).unwrap(),
        json!({"decision": {"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["rm", "-rf"]}}})
    );
    assert_eq!(
        answer(&a, &option("network-0")).unwrap(),
        json!({"decision": {"applyNetworkPolicyAmendment":
            {"network_policy_amendment": {"host": "example.org", "action": "deny"}}}})
    );
    assert_eq!(
        answer(&a, &Resolution::Declined(DeclinedResolution { note: None })).unwrap(),
        json!({"decision": "decline"})
    );
    assert!(answer(&a, &option("nope")).is_err());
    assert!(answer(&a, &answers(&[])).is_err());
}

#[test]
fn human_command_offers_one_time_decisions_only() {
    let req = ServerRequest::parse(
        "item/commandExecution/requestApproval",
        json!({"threadId": "t", "turnId": "u", "itemId": "c", "command": "deploy",
               "kind": "humanCommand", "startedAtMs": 1, "proposedExecpolicyAmendment": ["x"]}),
    );
    let (body, a) = open(&req, None).unwrap();
    let RequestBody::Permission(p) = body else {
        panic!()
    };
    let ids: Vec<&str> = p.permission.options.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, ["accept", "decline", "cancel"]);
    assert!(answer(&a, &option("accept_session")).is_err());
}

#[test]
fn permissions_grant_what_was_asked() {
    let asked = json!({"network": {"enabled": true}});
    let req = ServerRequest::parse(
        "item/permissions/requestApproval",
        json!({"threadId": "t", "turnId": "u", "itemId": "p", "cwd": "/w",
               "permissions": asked, "startedAtMs": 1}),
    );
    let (body, a) = open(&req, None).unwrap();
    let RequestBody::Permission(p) = body else {
        panic!()
    };
    assert_eq!(p.permission.title, "Grant network access");
    assert_eq!(
        answer(&a, &option("session")).unwrap(),
        json!({"permissions": asked, "scope": "session"})
    );
    assert_eq!(
        answer(&a, &option("deny")).unwrap(),
        json!({"permissions": {}, "scope": "turn"})
    );
}

#[test]
fn user_input_answers_use_labels() {
    let req = ServerRequest::parse(
        "item/tool/requestUserInput",
        json!({"threadId": "t", "turnId": "u", "itemId": "q", "isBlocking": true,
               "questions": [
                 {"id": "branch", "header": "Branch", "question": "Which branch?",
                  "isOther": true, "options": [{"label": "main", "description": ""},
                                               {"label": "dev", "description": "work"}]},
                 {"id": "why", "header": "Why", "question": "Why?"}]}),
    );
    let (body, a) = open(&req, None).unwrap();
    let RequestBody::Question(q) = body else {
        panic!()
    };
    assert_eq!(q.question.questions.len(), 2);
    assert!(q.question.questions[0].allow_other);
    let r = answers(&[
        (
            "branch",
            Answer {
                option_ids: vec!["1".into()],
                text: None,
            },
        ),
        (
            "why",
            Answer {
                option_ids: vec![],
                text: Some("tests".into()),
            },
        ),
    ]);
    assert_eq!(
        answer(&a, &r).unwrap(),
        json!({"answers": {"branch": {"answers": ["dev"]}, "why": {"answers": ["tests"]}}})
    );
    assert_eq!(
        answer(&a, &Resolution::Declined(Default::default())).unwrap(),
        json!({"answers": {}})
    );
    assert!(answer(&a, &option("0")).is_err());
}

#[test]
fn elicitation_forms_become_questions() {
    let req = ServerRequest::parse(
        "mcpServer/elicitation/request",
        json!({"threadId": "t", "turnId": "u", "serverName": "github", "mode": "form",
               "message": "Pick a repo",
               "requestedSchema": {"type": "object", "required": ["repo"], "properties": {
                   "repo": {"type": "string", "enum": ["a", "b"], "enumNames": ["A", "B"]},
                   "private": {"type": "boolean"},
                   "stars": {"type": "integer"}}}}),
    );
    let (body, a) = open(&req, None).unwrap();
    let RequestBody::Question(q) = body else {
        panic!()
    };
    assert_eq!(q.question.questions.len(), 3);
    let r = answers(&[
        (
            "repo",
            Answer {
                option_ids: vec!["b".into()],
                text: None,
            },
        ),
        (
            "private",
            Answer {
                option_ids: vec!["true".into()],
                text: None,
            },
        ),
        (
            "stars",
            Answer {
                option_ids: vec![],
                text: Some("7".into()),
            },
        ),
    ]);
    assert_eq!(
        answer(&a, &r).unwrap(),
        json!({"action": "accept", "content": {"repo": "b", "private": true, "stars": 7}})
    );
    // A required field skipped declines.
    assert_eq!(
        answer(&a, &answers(&[])).unwrap(),
        json!({"action": "decline", "content": null})
    );
    let bad = answers(&[(
        "stars",
        Answer {
            option_ids: vec![],
            text: Some("x".into()),
        },
    )]);
    assert!(answer(&a, &bad).is_err());
}

#[test]
fn url_elicitation_is_a_confirmation() {
    let req = ServerRequest::parse(
        "mcpServer/elicitation/request",
        json!({"threadId": "t", "serverName": "s", "mode": "url", "message": "Sign in",
               "url": "https://example.org/x", "elicitationId": "e"}),
    );
    let (body, a) = open(&req, None).unwrap();
    assert!(matches!(body, RequestBody::Permission(_)));
    assert_eq!(
        answer(&a, &option("accept")).unwrap(),
        json!({"action": "accept", "content": null})
    );
}

#[test]
fn other_server_requests_are_not_opened() {
    let req = ServerRequest::parse("item/tool/call", json!({}));
    assert!(open(&req, None).is_none());
}
