//! Builders for the built-in scripts.

use ac_protocol::driver::{DriverItem, DriverRequest};
use ac_protocol::model::{
    ContextUsage, Cost, CostSource, DeltaChannel, ItemBody, ItemPatch, ItemStatus, Liveness,
    ModelUsage, PermissionOption, PermissionOptionKind, PermissionPrompt, PermissionRequest,
    PlanEntry, PlanEntryStatus, PlanItem, Question, QuestionOption, QuestionPrompt,
    QuestionRequest, RequestBody, TokenUsage, ToolCallItem, ToolContent, ToolDiff, ToolInfo,
    ToolKind, ToolLocation, ToolTerminal, Usage,
};
use serde_json::json;

use crate::mock::script::Step;

pub(super) fn msg(text: &str) -> Step {
    Step::Message {
        text: text.to_owned(),
        chunk: Some(8),
        interval_ms: 0,
        id: None,
        parent_id: None,
    }
}

pub(super) fn end(usage: Usage) -> Step {
    Step::End {
        stop_reason: None,
        usage: Some(usage),
    }
}

pub(super) fn start(item: DriverItem) -> Step {
    Step::Start { item }
}

pub(super) fn stream_out(id: &str, text: &str) -> Step {
    Step::Stream {
        item_id: id.to_owned(),
        channel: DeltaChannel::Output,
        text: text.to_owned(),
        chunk: Some(16),
        interval_ms: 50,
    }
}

pub(super) fn complete(id: &str) -> Step {
    Step::Complete {
        item_id: id.to_owned(),
        status: None,
        body: None,
    }
}

pub(super) fn update_body(id: &str, body: ItemBody) -> Step {
    Step::Update {
        item_id: id.to_owned(),
        patch: ItemPatch {
            status: None,
            body: Some(body),
        },
    }
}

pub(super) fn tool_body(
    name: &str,
    kind: ToolKind,
    title: &str,
    content: Vec<ToolContent>,
) -> ToolCallItem {
    ToolCallItem {
        tool: ToolInfo {
            name: name.to_owned(),
            kind,
            title: Some(title.to_owned()),
        },
        input: None,
        content,
        locations: vec![],
    }
}

pub(super) fn tool(
    id: &str,
    name: &str,
    kind: ToolKind,
    title: &str,
    content: Vec<ToolContent>,
) -> DriverItem {
    DriverItem {
        id: id.to_owned(),
        parent_id: None,
        status: ItemStatus::InProgress,
        body: ItemBody::ToolCall(tool_body(name, kind, title, content)),
    }
}

pub(super) fn terminal(command: &str, output: &str, exit_code: Option<i32>) -> ToolContent {
    ToolContent::Terminal(ToolTerminal {
        command: command.to_owned(),
        cwd: None,
        output: output.to_owned(),
        exit_code,
        truncated: false,
    })
}

pub(super) fn tokens(input: u64, output: u64) -> TokenUsage {
    TokenUsage {
        input: Some(input),
        output: Some(output),
        cache_read: Some(input / 2),
        cache_write: None,
        reasoning: None,
    }
}

pub(super) fn usd(amount: f64) -> Cost {
    Cost {
        amount,
        currency: "USD".into(),
        source: CostSource::Reported,
    }
}

pub(super) fn basic_usage() -> Usage {
    Usage {
        tokens: Some(tokens(120, 30)),
        cost: Some(usd(0.0012)),
        context: Some(ContextUsage {
            used: 150,
            size: 100_000,
        }),
        ..Usage::default()
    }
}

pub(super) fn long() -> Vec<Step> {
    let text = (1..=30)
        .map(|i| {
            format!(
                "Paragraph {i}. This is a long, deterministic reply from the mock driver, \
                 streamed in small pieces so clients can show text arriving over time."
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    vec![
        Step::Message {
            text,
            chunk: Some(16),
            interval_ms: 0,
            id: None,
            parent_id: None,
        },
        end(basic_usage()),
    ]
}

pub(super) fn slow_text() -> String {
    "This reply streams slowly on purpose, four characters at a time, so that a client \
     can disconnect and reconnect while it is still arriving and check that nothing is \
     lost or repeated. It ends with this sentence."
        .to_owned()
}

pub(super) fn diff() -> Vec<Step> {
    let unified = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n \
                   pub fn answer() -> u32 {\n-    41\n+    42\n }\n";
    let mut started = tool("edit", "edit", ToolKind::Edit, "Edit src/lib.rs", vec![]);
    if let ItemBody::ToolCall(t) = &mut started.body {
        t.input = Some(json!({"path": "src/lib.rs"}));
        t.locations = vec![ToolLocation {
            path: "src/lib.rs".into(),
            line: Some(2),
        }];
    }
    let mut body = tool_body(
        "edit",
        ToolKind::Edit,
        "Edit src/lib.rs",
        vec![ToolContent::Diff(ToolDiff {
            path: "src/lib.rs".into(),
            unified: unified.into(),
            added: 1,
            removed: 1,
            truncated: false,
        })],
    );
    body.input = Some(json!({"path": "src/lib.rs"}));
    body.locations = vec![ToolLocation {
        path: "src/lib.rs".into(),
        line: Some(2),
    }];
    vec![
        msg("I will fix the answer."),
        start(started),
        update_body("edit", ItemBody::ToolCall(body)),
        complete("edit"),
        msg("Changed `src/lib.rs`: the answer is now 42."),
        end(basic_usage()),
    ]
}

pub(super) fn command_run(id: &str, command: &str, output: &str) -> Vec<Step> {
    vec![
        stream_out(id, output),
        update_body(
            id,
            ItemBody::ToolCall(tool_body(
                "bash",
                ToolKind::Execute,
                &format!("Run `{command}`"),
                vec![terminal(command, "", Some(0))],
            )),
        ),
        complete(id),
    ]
}

pub(super) fn command() -> Vec<Step> {
    let mut steps = vec![start(tool(
        "cmd",
        "bash",
        ToolKind::Execute,
        "Run `cargo test`",
        vec![terminal("cargo test", "", None)],
    ))];
    steps.extend(command_run(
        "cmd",
        "cargo test",
        "running 3 tests\ntest a ... ok\ntest b ... ok\ntest c ... ok\n\ntest result: ok.\n",
    ));
    steps.push(msg("All 3 tests pass."));
    steps.push(end(basic_usage()));
    steps
}

pub(super) fn permission() -> Vec<Step> {
    let option = |id: &str, label: &str, kind| PermissionOption {
        id: id.into(),
        label: label.into(),
        kind,
    };
    let request = DriverRequest {
        id: "perm".into(),
        item_id: Some("cmd".into()),
        liveness: Liveness::Live,
        body: RequestBody::Permission(PermissionRequest {
            permission: PermissionPrompt {
                title: "Run `rm -rf build`".into(),
                description: Some("Deletes the build directory.".into()),
                options: vec![
                    option("allow", "Allow once", PermissionOptionKind::AllowOnce),
                    option("always", "Always allow", PermissionOptionKind::AllowAlways),
                    option("deny", "Deny", PermissionOptionKind::Deny),
                ],
            },
        }),
    };
    let mut allowed = command_run("cmd", "rm -rf build", "removed build/\n");
    allowed.push(msg("Done: removed `build/`."));
    let denied = vec![
        Step::Complete {
            item_id: "cmd".into(),
            status: Some(ItemStatus::Cancelled),
            body: None,
        },
        msg("Permission denied ({resolution}); I did not run the command."),
    ];
    vec![
        start(tool(
            "cmd",
            "bash",
            ToolKind::Execute,
            "Run `rm -rf build`",
            vec![terminal("rm -rf build", "", None)],
        )),
        Step::Request {
            request,
            on: [
                ("allow".to_owned(), allowed.clone()),
                ("always".to_owned(), allowed),
                ("deny".to_owned(), denied.clone()),
            ]
            .into_iter()
            .collect(),
            otherwise: denied,
        },
        end(basic_usage()),
    ]
}

pub(super) fn question() -> Vec<Step> {
    let opt = |id: &str, label: &str| QuestionOption {
        id: id.into(),
        label: label.into(),
        description: None,
    };
    let request = DriverRequest {
        id: "ask".into(),
        item_id: None,
        liveness: Liveness::Live,
        body: RequestBody::Question(QuestionRequest {
            question: QuestionPrompt {
                questions: vec![
                    Question {
                        id: "branch".into(),
                        header: Some("Branch".into()),
                        text: "Which branch should I use?".into(),
                        options: Some(vec![opt("main", "main"), opt("dev", "dev")]),
                        multi: false,
                        allow_other: true,
                        secret: false,
                    },
                    Question {
                        id: "note".into(),
                        header: None,
                        text: "Anything else?".into(),
                        options: None,
                        multi: false,
                        allow_other: false,
                        secret: false,
                    },
                ],
            },
        }),
    };
    vec![
        Step::Request {
            request,
            on: [(
                "answers".to_owned(),
                vec![msg("You answered: {resolution}")],
            )]
            .into_iter()
            .collect(),
            otherwise: vec![msg("No answer; carrying on with defaults.")],
        },
        end(basic_usage()),
    ]
}

pub(super) fn plan_body(statuses: [PlanEntryStatus; 3]) -> ItemBody {
    let texts = ["Read the code", "Make the change", "Run the tests"];
    ItemBody::Plan(PlanItem {
        entries: texts
            .iter()
            .zip(statuses)
            .map(|(t, status)| PlanEntry {
                text: (*t).to_owned(),
                status,
            })
            .collect(),
    })
}

pub(super) fn plan() -> Vec<Step> {
    use PlanEntryStatus::{Completed as C, InProgress as I, Pending as P};
    vec![
        start(DriverItem {
            id: "plan".into(),
            parent_id: None,
            status: ItemStatus::InProgress,
            body: plan_body([P, P, P]),
        }),
        update_body("plan", plan_body([I, P, P])),
        Step::Sleep { ms: 10 },
        update_body("plan", plan_body([C, I, P])),
        Step::Sleep { ms: 10 },
        update_body("plan", plan_body([C, C, I])),
        Step::Complete {
            item_id: "plan".into(),
            status: None,
            body: Some(plan_body([C, C, C])),
        },
        msg("All steps of the plan are done."),
        end(basic_usage()),
    ]
}

pub(super) fn subagent() -> Vec<Step> {
    let mut read = tool("read", "read", ToolKind::Read, "Read src/lib.rs", vec![]);
    read.parent_id = Some("agent".into());
    let mut read_done = tool_body(
        "read",
        ToolKind::Read,
        "Read src/lib.rs",
        vec![ToolContent::text("pub mod a;\npub mod b;\npub mod c;\n")],
    );
    read_done.locations = vec![ToolLocation {
        path: "src/lib.rs".into(),
        line: None,
    }];
    vec![
        start(tool(
            "agent",
            "task",
            ToolKind::Subagent,
            "Explore the codebase",
            vec![],
        )),
        Step::Message {
            text: "Looking at the crate root.".into(),
            chunk: Some(8),
            interval_ms: 0,
            id: Some("sub-msg".into()),
            parent_id: Some("agent".into()),
        },
        start(read),
        update_body("read", ItemBody::ToolCall(read_done)),
        complete("read"),
        Step::Complete {
            item_id: "agent".into(),
            status: None,
            body: Some(ItemBody::ToolCall(tool_body(
                "task",
                ToolKind::Subagent,
                "Explore the codebase",
                vec![ToolContent::text("Found 3 modules: a, b, c.")],
            ))),
        },
        msg("The subagent found 3 modules."),
        end(basic_usage()),
    ]
}

pub(super) fn usage() -> Vec<Step> {
    let running = |input, output, cost| Usage {
        tokens: Some(tokens(input, output)),
        cost: Some(usd(cost)),
        ..Usage::default()
    };
    let final_usage = Usage {
        tokens: Some(tokens(1500, 400)),
        cost: Some(usd(0.021)),
        context: Some(ContextUsage {
            used: 1900,
            size: 100_000,
        }),
        tool_calls: Some(1),
        models: vec![
            ModelUsage {
                model: "mock-small".into(),
                tokens: Some(tokens(1000, 300)),
                cost: Some(usd(0.006)),
            },
            ModelUsage {
                model: "mock-large".into(),
                tokens: Some(tokens(500, 100)),
                cost: Some(usd(0.015)),
            },
        ],
        ..Usage::default()
    };
    vec![
        msg("Counting tokens."),
        Step::Usage {
            usage: running(500, 100, 0.005),
        },
        Step::Usage {
            usage: running(1200, 300, 0.015),
        },
        msg("Done counting."),
        end(final_usage),
    ]
}
