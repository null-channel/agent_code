//! The mock's built-in scripts, by name.
//!
//! | Name | Shows |
//! |------|-------|
//! | `plain` | A reply echoing the prompt (`You said: ...`), with usage. The default. |
//! | `long` | A long reply streamed in many small deltas. |
//! | `reasoning` | Reasoning, then a reply. Needs `reasoning`. |
//! | `diff` | An edit tool call that gains a diff, then a reply. |
//! | `command` | A command whose terminal output streams, then its exit code. |
//! | `permission` | A command behind a permission request: options `allow`, `always`, `deny`; declining counts as deny. |
//! | `question` | A question request (a choice and free text); the reply echoes the answers. Needs `questions`. |
//! | `plan` | A plan whose entries progress, then complete. Needs `plan`. |
//! | `subagent` | A subagent tool call with nested items (`parent_id`). Needs `subagents`. |
//! | `usage` | Running usage, then final usage with per-model figures and cost. Needs `usage`. |
//! | `rate_limit` | A rate-limit warning. Needs `rate_limits`. |
//! | `config_change` | The harness switches the model by itself (`config_changed`). |
//! | `interrupt` | A command that runs until the turn is interrupted. |
//! | `fail` | A turn that fails (stop reason `error`). |
//! | `fatal` | The harness crashes mid-turn (`fatal`). |
//! | `slow` | A reply streamed 4 characters every 250 ms (about 15 s), for reconnect tests. |
//! | `history` | Lists the conversation's earlier prompts (shows resume, fork and rewind). |

mod build;

use ac_protocol::driver::{RateLimitInfo, RateLimitStatus};
use ac_protocol::model::{Capabilities, CostDetail, Reasoning, Rewind, ToolKind, UsageDetail};

use super::script::{Script, Step};
use build::{
    basic_usage, command, diff, end, long, msg, permission, plan, question, slow_text, start,
    stream_out, subagent, terminal, tool, usage,
};

/// Every built-in script name, in the table's order.
pub fn names() -> &'static [&'static str] {
    &[
        "plain",
        "long",
        "reasoning",
        "diff",
        "command",
        "permission",
        "question",
        "plan",
        "subagent",
        "usage",
        "rate_limit",
        "config_change",
        "interrupt",
        "fail",
        "fatal",
        "slow",
        "history",
    ]
}

/// True when `caps` declare the capability named like a `Capabilities`
/// field. Unknown names are not declared.
pub fn declares(caps: &Capabilities, name: &str) -> bool {
    match name {
        "resume" => caps.resume,
        "steer" => caps.steer,
        "fork" => caps.fork,
        "rewind" => caps.rewind != Rewind::None,
        "images" => caps.images,
        "reasoning" => caps.reasoning != Reasoning::None,
        "plan" => caps.plan,
        "questions" => caps.questions,
        "subagents" => caps.subagents,
        "usage" => caps.usage != UsageDetail::None,
        "cost" => caps.cost != CostDetail::None,
        "rate_limits" => caps.rate_limits,
        "mcp_passthrough" => caps.mcp_passthrough,
        _ => false,
    }
}

/// The built-in script with this name.
pub fn get(name: &str) -> Option<Script> {
    let (description, requires, steps) = match name {
        "plain" => (
            "A reply echoing the prompt.",
            vec![],
            vec![msg("You said: {prompt}"), end(basic_usage())],
        ),
        "long" => ("A long streamed reply.", vec![], long()),
        "reasoning" => (
            "Reasoning, then a reply.",
            vec!["reasoning"],
            vec![
                Step::Reasoning {
                    text: "The user wants an answer. I will think briefly, then reply.".into(),
                    summarized: false,
                    chunk: Some(12),
                    interval_ms: 0,
                    id: Some("think".into()),
                    parent_id: None,
                },
                msg("Here is my answer after thinking."),
                end(basic_usage()),
            ],
        ),
        "diff" => ("An edit tool call with a diff.", vec![], diff()),
        "command" => ("A command with streamed output.", vec![], command()),
        "permission" => (
            "A command behind a permission request.",
            vec![],
            permission(),
        ),
        "question" => ("A question request.", vec!["questions"], question()),
        "plan" => ("A plan that updates.", vec!["plan"], plan()),
        "subagent" => (
            "A subagent with nested items.",
            vec!["subagents"],
            subagent(),
        ),
        "usage" => ("Per-model usage and cost.", vec!["usage"], usage()),
        "rate_limit" => (
            "A rate-limit warning.",
            vec!["rate_limits"],
            vec![
                Step::RateLimit {
                    info: RateLimitInfo {
                        status: RateLimitStatus::Warning,
                        limit: Some("five_hour".into()),
                        used_fraction: Some(0.85),
                        resets_at: None,
                        message: Some("85% of the five-hour limit used".into()),
                    },
                },
                msg("Careful: we are close to the rate limit."),
            ],
        ),
        "config_change" => (
            "The harness switches the model by itself.",
            vec![],
            vec![
                msg("Switching to the large model."),
                Step::SetConfig {
                    key: "model".into(),
                    value: "mock-large".into(),
                    capabilities: None,
                },
                msg("Now running on mock-large."),
            ],
        ),
        "interrupt" => (
            "A command that runs until interrupted.",
            vec![],
            vec![
                start(tool(
                    "cmd",
                    "bash",
                    ToolKind::Execute,
                    "Run `sleep 1000`",
                    vec![terminal("sleep 1000", "", None)],
                )),
                stream_out("cmd", "waiting...\n"),
                Step::WaitForInterrupt,
            ],
        ),
        "fail" => (
            "A failed turn.",
            vec![],
            vec![
                msg("Trying..."),
                Step::Fail {
                    message: "the mock model returned an error".into(),
                },
            ],
        ),
        "fatal" => (
            "The harness crashes mid-turn.",
            vec![],
            vec![
                start(tool(
                    "cmd",
                    "bash",
                    ToolKind::Execute,
                    "Run `make`",
                    vec![terminal("make", "", None)],
                )),
                stream_out("cmd", "building...\n"),
                Step::Fatal {
                    message: "the mock harness crashed".into(),
                },
            ],
        ),
        "slow" => (
            "A slow stream, for reconnect tests.",
            vec![],
            vec![Step::Message {
                text: slow_text(),
                chunk: Some(4),
                interval_ms: 250,
                id: None,
                parent_id: None,
            }],
        ),
        "history" => (
            "Lists the conversation's earlier prompts.",
            vec![],
            vec![msg("Conversation so far:\n{history}")],
        ),
        _ => return None,
    };
    Some(Script {
        description: description.to_owned(),
        requires: requires.into_iter().map(str::to_owned).collect(),
        steps,
    })
}
