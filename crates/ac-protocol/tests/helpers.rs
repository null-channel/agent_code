//! Identifiers, timestamps and the small model helpers.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use ac_protocol::driver::DriverError;
use ac_protocol::error::ErrorCode;
use ac_protocol::model::{
    AgentMessageItem, ConfigValue, DeltaChannel, Item, ItemBody, ItemPatch, ItemStatus,
    PermissionMode, RequiredScope, Scope, SessionConfig, ToolCallItem, ToolContent, ToolInfo,
    ToolKind, ToolTerminal,
};
use ac_protocol::{IdError, SessionId, Timestamp, TurnId};
use serde_json::json;

#[test]
fn ids_have_prefixes_and_sort_by_creation() {
    let a = SessionId::generate();
    let b = SessionId::generate();
    assert!(a.as_str().starts_with("ses_"));
    assert_eq!(a.as_str().len(), 4 + 32);
    assert!(a < b, "UUIDv7 ids sort by creation time");
    assert_eq!(SessionId::parse(a.as_str()).unwrap(), a);
    assert!(matches!(
        SessionId::parse("trn_1"),
        Err(IdError::WrongPrefix {
            expected: "ses_",
            ..
        })
    ));
    assert!(matches!(
        SessionId::parse("ses_"),
        Err(IdError::BadBody { .. })
    ));
    assert!(matches!(
        SessionId::parse("ses_a b"),
        Err(IdError::BadBody { .. })
    ));
    assert!(serde_json::from_value::<TurnId>(json!("ses_1")).is_err());
    assert_eq!(serde_json::to_value(&a).unwrap(), json!(a.as_str()));
}

#[test]
fn timestamps_are_utc_milliseconds() {
    let t = Timestamp::parse("2026-11-29T23:41:07.123456+01:00").unwrap();
    assert_eq!(t.to_string(), "2026-11-29T22:41:07.123Z");
    let t2: Timestamp = serde_json::from_value(json!("2026-11-29T22:41:07Z")).unwrap();
    assert_eq!(
        serde_json::to_value(t2).unwrap(),
        json!("2026-11-29T22:41:07.000Z")
    );
    assert!(Timestamp::parse("yesterday").is_err());
    let now = Timestamp::now();
    assert_eq!(Timestamp::from_unix_millis(now.unix_millis()).unwrap(), now);
}

fn item(body: ItemBody) -> Item {
    Item {
        id: "itm_1".parse().unwrap(),
        turn_id: "trn_1".parse().unwrap(),
        parent_id: None,
        status: ItemStatus::InProgress,
        created_at: Timestamp::now(),
        completed_at: None,
        body,
    }
}

#[test]
fn deltas_and_patches_apply() {
    let mut msg = item(ItemBody::AgentMessage(AgentMessageItem {
        text: "He".into(),
    }));
    assert!(msg.apply_delta(&DeltaChannel::Text, "llo"));
    assert!(!msg.apply_delta(&DeltaChannel::Output, "x"));
    let ItemBody::AgentMessage(m) = &msg.body else {
        panic!()
    };
    assert_eq!(m.text, "Hello");

    let mut call = item(ItemBody::ToolCall(ToolCallItem {
        tool: ToolInfo {
            name: "bash".into(),
            kind: ToolKind::Execute,
            title: None,
        },
        input: None,
        content: vec![],
        locations: vec![],
    }));
    assert!(
        !call.apply_delta(&DeltaChannel::Output, "x"),
        "no terminal block yet"
    );
    let mut body = call.body.clone();
    if let ItemBody::ToolCall(t) = &mut body {
        t.content.push(ToolContent::Terminal(ToolTerminal {
            command: "ls".into(),
            cwd: None,
            output: String::new(),
            exit_code: None,
            truncated: false,
        }));
    }
    assert!(call.apply_patch(&ItemPatch {
        status: None,
        body: Some(body)
    }));
    assert!(call.apply_delta(&DeltaChannel::Output, "a\n"));
    let wrong = ItemPatch {
        status: Some(ItemStatus::Completed),
        body: Some(ItemBody::AgentMessage(AgentMessageItem {
            text: String::new(),
        })),
    };
    assert!(!call.apply_patch(&wrong), "kind must not change");
    assert_eq!(call.status, ItemStatus::InProgress);
}

#[test]
fn session_config_set() {
    let mut c = SessionConfig::default();
    assert!(c.set("model", "m1".into()));
    assert!(c.set("permission_mode", "plan".into()));
    assert!(c.set("verbose", ConfigValue::Bool(true)));
    assert!(!c.set("effort", ConfigValue::Number(3.0)));
    assert_eq!(c.model.as_deref(), Some("m1"));
    assert_eq!(c.permission_mode, Some(PermissionMode::Plan));
    assert_eq!(c.options["verbose"], ConfigValue::Bool(true));
    assert_eq!(c.effort, None);
}

#[test]
fn scopes_are_exact_membership() {
    assert!(RequiredScope::None.is_satisfied_by(&[]));
    assert!(RequiredScope::Any.is_satisfied_by(&[]));
    assert!(RequiredScope::Read.is_satisfied_by(&[Scope::Read]));
    assert!(!RequiredScope::Read.is_satisfied_by(&[Scope::Admin]));
}

#[test]
fn driver_errors_map_to_rpc_errors() {
    let e = DriverError::Unsupported {
        capability: "fork".into(),
    };
    let o = e.to_error_object();
    assert_eq!(o.code, ErrorCode::UNSUPPORTED);
    assert_eq!(o.data.as_ref().unwrap().capability.as_deref(), Some("fork"));
    assert_eq!(DriverError::from_error_object(&o), e);
    let e = DriverError::Crashed {
        message: "exit 1".into(),
    };
    let o = e.to_error_object();
    assert_eq!(o.code, ErrorCode::DRIVER_ERROR);
    assert_eq!(o.data.as_ref().unwrap().detail.as_deref(), Some("exit 1"));
    assert_eq!(DriverError::from_error_object(&o), e);
}

fn terminal(command: &str, output: &str) -> ToolContent {
    ToolContent::Terminal(ToolTerminal {
        command: command.into(),
        cwd: None,
        output: output.into(),
        exit_code: None,
        truncated: false,
    })
}

fn tool_call(content: Vec<ToolContent>) -> ItemBody {
    ItemBody::ToolCall(ToolCallItem {
        tool: ToolInfo {
            name: "bash".into(),
            kind: ToolKind::Execute,
            title: None,
        },
        input: None,
        content,
        locations: vec![],
    })
}

fn outputs(item: &Item) -> Vec<String> {
    let ItemBody::ToolCall(t) = &item.body else {
        panic!("not a tool call")
    };
    t.content
        .iter()
        .filter_map(|c| match c {
            ToolContent::Terminal(t) => Some(t.output.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn driver_patches_keep_accumulated_delta_text() {
    // Agent message: an empty text in the patch keeps the streamed text.
    let mut msg = item(ItemBody::AgentMessage(AgentMessageItem {
        text: "Hello".into(),
    }));
    let patch = ItemPatch {
        status: None,
        body: Some(ItemBody::AgentMessage(AgentMessageItem {
            text: String::new(),
        })),
    };
    let mut client_copy = msg.clone();
    assert!(msg.merge_driver_patch(&patch));
    assert!(matches!(&msg.body, ItemBody::AgentMessage(m) if m.text == "Hello"));
    // The client-side helper replaces: the server never sends such a patch.
    assert!(client_copy.apply_patch(&patch));
    assert!(matches!(&client_copy.body, ItemBody::AgentMessage(m) if m.text.is_empty()));

    // A non-empty text replaces.
    let replace = ItemPatch {
        status: None,
        body: Some(ItemBody::AgentMessage(AgentMessageItem {
            text: "Bye".into(),
        })),
    };
    assert!(msg.merge_driver_patch(&replace));
    assert!(matches!(&msg.body, ItemBody::AgentMessage(m) if m.text == "Bye"));

    // Tool call: same commands in the same order, so empty outputs keep the
    // accumulated ones; a non-empty output replaces.
    let mut call = item(tool_call(vec![
        terminal("one", "out one\n"),
        ToolContent::text("note"),
        terminal("two", "out two\n"),
    ]));
    let patch = ItemPatch {
        status: Some(ItemStatus::InProgress),
        body: Some(tool_call(vec![
            terminal("one", ""),
            terminal("two", "replaced\n"),
        ])),
    };
    assert!(call.merge_driver_patch(&patch));
    assert_eq!(outputs(&call), ["out one\n", "replaced\n"]);

    // Reordered commands: applied as given, no output moves under another.
    let mut call = item(tool_call(vec![
        terminal("one", "out one\n"),
        terminal("two", "out two\n"),
    ]));
    let reordered = ItemPatch {
        status: None,
        body: Some(tool_call(vec![terminal("two", ""), terminal("one", "")])),
    };
    assert!(call.merge_driver_patch(&reordered));
    assert_eq!(outputs(&call), ["", ""]);

    // A different number of terminal blocks: applied as given.
    let mut call = item(tool_call(vec![terminal("one", "out one\n")]));
    let more = ItemPatch {
        status: None,
        body: Some(tool_call(vec![terminal("one", ""), terminal("two", "")])),
    };
    assert!(call.merge_driver_patch(&more));
    assert_eq!(outputs(&call), ["", ""]);

    // An empty `content` replaces the whole list: it clears it.
    let mut call = item(tool_call(vec![terminal("one", "out one\n")]));
    let cleared = ItemPatch {
        status: None,
        body: Some(tool_call(vec![])),
    };
    assert!(call.merge_driver_patch(&cleared));
    let ItemBody::ToolCall(t) = &call.body else {
        panic!()
    };
    assert!(t.content.is_empty());

    // Kinds must match.
    assert!(!call.merge_driver_patch(&replace));
}

#[test]
fn item_completed_in_progress_means_completed() {
    use ac_protocol::driver::DriverItem;
    let mut it: DriverItem =
        serde_json::from_value(json!({"id": "local-1", "kind": "agent_message", "text": "done"}))
            .unwrap();
    assert_eq!(
        it.status,
        ItemStatus::InProgress,
        "absent status reads as in_progress"
    );
    it.normalize_completed();
    assert_eq!(it.status, ItemStatus::Completed);
    let mut failed = it.clone();
    failed.status = ItemStatus::Failed;
    failed.normalize_completed();
    assert_eq!(failed.status, ItemStatus::Failed);
    let mut unknown = it.clone();
    unknown.status = ItemStatus::Unknown("paused".into());
    unknown.normalize_completed();
    assert_eq!(
        unknown.status,
        ItemStatus::Completed,
        "item_completed is final"
    );
}

#[test]
fn image_data_can_be_elided() {
    use ac_protocol::model::{ContentBlock, ImageBlock, UserMessageItem};
    let mut msg = item(ItemBody::UserMessage(UserMessageItem {
        content: vec![
            ContentBlock::text("look"),
            ContentBlock::Image(ImageBlock {
                media_type: "image/png".into(),
                data: Some("aGVsbG8=".into()),
                size: None,
            }),
        ],
    }));
    assert!(msg.elide_image_data());
    let ItemBody::UserMessage(m) = &msg.body else {
        panic!()
    };
    let ContentBlock::Image(img) = &m.content[1] else {
        panic!()
    };
    assert!(img.is_elided());
    assert_eq!(img.size, Some(5), "`hello` is 5 bytes");
    assert!(!msg.elide_image_data(), "nothing left to elide");
}

#[test]
fn config_numbers_compare_equal_across_languages() {
    let from_js: ConfigValue = serde_json::from_value(json!(1)).unwrap();
    let from_rust: ConfigValue = serde_json::from_value(json!(1.0)).unwrap();
    assert_eq!(from_js, from_rust);
    assert_eq!(from_js, ConfigValue::Number(1.0));
    assert_eq!(serde_json::to_value(&from_rust).unwrap(), json!(1));
    assert_eq!(
        serde_json::to_value(ConfigValue::Number(0.5)).unwrap(),
        json!(0.5)
    );
    assert_eq!(from_js.as_f64(), Some(1.0));
}

#[test]
fn invalid_param_names_the_field() {
    use ac_protocol::error::ErrorObject;
    let e = ErrorObject::invalid_param("path", "`../x` escapes the root");
    assert_eq!(e.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(e.data.as_ref().unwrap().field.as_deref(), Some("path"));
}

#[test]
fn rewound_turns_are_kept() {
    use ac_protocol::model::Turn;
    let t: Turn = serde_json::from_value(json!({
        "id": "trn_1", "session_id": "ses_1", "index": 2, "status": "completed",
        "started_at": "2026-11-29T22:41:07.120Z", "rewound_at": "2026-11-29T23:00:00.000Z"
    }))
    .unwrap();
    assert!(t.is_rewound());
}
