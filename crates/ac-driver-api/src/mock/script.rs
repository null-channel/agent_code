//! Mock scripts: what a mock turn does, as data.
//!
//! A [`Script`] is a list of [`Step`]s, serialisable as JSON with the step
//! kind in `op`:
//!
//! ```json
//! {"description": "Asks before running a command",
//!  "requires": [],
//!  "steps": [
//!    {"op": "message", "text": "Echo: {prompt}", "chunk": 8},
//!    {"op": "request",
//!     "request": {"id": "p1", "liveness": "live", "kind": "permission",
//!                 "permission": {"title": "Run `ls`", "options": [
//!                   {"id": "allow", "label": "Allow", "kind": "allow_once"},
//!                   {"id": "deny", "label": "Deny", "kind": "deny"}]}},
//!     "on": {"allow": [{"op": "message", "text": "Ran it."}]},
//!     "otherwise": [{"op": "end", "stop_reason": "end_turn"}]},
//!    {"op": "sleep", "ms": 100}
//!  ]}
//! ```
//!
//! The mock wraps every script in `turn_started` and `turn_completed`: a
//! script that runs out of steps ends the turn with `end_turn`.
//!
//! Ids in steps are local to the turn. The mock prefixes item and request
//! ids (including `parent_id` and a request's `item_id`) with the turn id,
//! so a script can run in many turns of one session. `emit` steps are sent
//! exactly as written, with no prefixing and no checks: they exist to
//! produce any event, including invalid sequences for testing validators.
//!
//! Text in `message`, `reasoning` and `stream` steps, and the title in
//! `session_title` steps, may use placeholders:
//! `{prompt}` (the prompt without its script line), `{resolution}` (the
//! answer to the latest request), `{history}` (earlier prompts of the
//! conversation, numbered) and `{turn}` (the turn id).
//!
//! Usage in `usage`, `session_title` and `end` steps is trimmed to what the session's
//! capabilities declare (no tokens without per-turn usage, no per-model
//! figures without `per_model`, no cost with `cost: none`), so one script
//! stays valid for every capability set.

use std::collections::BTreeMap;

use ac_protocol::driver::{DriverEvent, DriverItem, DriverRequest, RateLimitInfo};
use ac_protocol::model::{
    Capabilities, ConfigValue, DeltaChannel, ItemBody, ItemPatch, ItemStatus, StopReason, Usage,
};
use serde::{Deserialize, Serialize};

/// A mock turn's behaviour.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Script {
    /// One sentence about what the script shows.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Capabilities the script needs, by `Capabilities` field name
    /// (`questions`, `plan`, `reasoning`, `subagents`, `rate_limits`,
    /// `usage`, `cost`, ...). Selected on a session without one, the turn
    /// fails with a message naming it instead of faking it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    /// What to do, in order.
    pub steps: Vec<Step>,
}

/// One step of a [`Script`], tagged by `op`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Step {
    /// Sends this event exactly as written: no id prefixing, no checks.
    Emit {
        /// The event.
        event: DriverEvent,
    },
    /// An `agent_message`: started, streamed as deltas, completed.
    Message {
        /// The text (placeholders allowed).
        text: String,
        /// Characters per delta. The whole text in one delta when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chunk: Option<usize>,
        /// Pause between deltas, in milliseconds.
        #[serde(default, skip_serializing_if = "is_zero")]
        interval_ms: u64,
        /// Local item id; generated when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Local id of the enclosing item.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_id: Option<String>,
    },
    /// A `reasoning` item: started, streamed as deltas, completed.
    Reasoning {
        /// The text (placeholders allowed).
        text: String,
        /// True when the text is a summary.
        #[serde(default)]
        summarized: bool,
        /// Characters per delta. The whole text in one delta when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chunk: Option<usize>,
        /// Pause between deltas, in milliseconds.
        #[serde(default, skip_serializing_if = "is_zero")]
        interval_ms: u64,
        /// Local item id; generated when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Local id of the enclosing item.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_id: Option<String>,
    },
    /// Starts an item (`item_started`). Its id is local.
    Start {
        /// The item, normally `in_progress`.
        item: DriverItem,
    },
    /// Streams text into an item in progress as deltas.
    Stream {
        /// Local item id.
        item_id: String,
        /// Which field.
        channel: DeltaChannel,
        /// The text (placeholders allowed).
        text: String,
        /// Characters per delta. The whole text in one delta when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chunk: Option<usize>,
        /// Pause between deltas, in milliseconds.
        #[serde(default, skip_serializing_if = "is_zero")]
        interval_ms: u64,
    },
    /// Updates an item in progress (`item_updated`).
    Update {
        /// Local item id.
        item_id: String,
        /// The patch, with driver-side semantics.
        patch: ItemPatch,
    },
    /// Completes an item in progress with what it accumulated, or with
    /// `body` when given.
    Complete {
        /// Local item id.
        item_id: String,
        /// Final status; `completed` when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<ItemStatus>,
        /// Final body replacing the accumulated one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<ItemBody>,
    },
    /// Opens a request, waits for its resolution, then runs the matching
    /// branch and carries on after this step. Branch keys: a permission
    /// option id, `answers` for a question's answers, `declined` (also used
    /// for an unknown resolution type). With no matching branch,
    /// `otherwise` runs. An interrupt while waiting withdraws the request
    /// and ends the turn as interrupted.
    Request {
        /// The request; its id and `item_id` are local.
        request: DriverRequest,
        /// Steps by resolution key.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        on: BTreeMap<String, Vec<Step>>,
        /// Steps when no key matches.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        otherwise: Vec<Step>,
    },
    /// Waits, on Tokio's clock (instant under a paused clock). An interrupt
    /// ends the wait and the turn.
    Sleep {
        /// Milliseconds.
        ms: u64,
    },
    /// Waits until the turn is interrupted (or the session closed), then
    /// ends it as interrupted.
    WaitForInterrupt,
    /// Sends `usage` (trimmed to the capabilities).
    Usage {
        /// The turn's running totals.
        usage: Usage,
    },
    /// Sends `rate_limit`.
    RateLimit {
        /// The state.
        info: RateLimitInfo,
    },
    /// The harness changes a config value by itself: updates the session's
    /// configuration (and capabilities, when given) and sends
    /// `config_changed`.
    SetConfig {
        /// The key, as in `set_config`.
        key: String,
        /// The new value.
        value: ConfigValue,
        /// New complete capabilities, when they change too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capabilities: Option<Capabilities>,
    },
    /// The agent names the session: sends `session_title` with this title
    /// (placeholders allowed) and, when given, `usage` (trimmed to the
    /// capabilities) as what making the title cost. The mock never names a
    /// session unless a script has this step. It goes through the emitter,
    /// so an empty title or a second title in one session fails the turn;
    /// use `emit` to send one regardless.
    SessionTitle {
        /// The title (placeholders allowed).
        title: String,
        /// What making the title cost; absent when it cost nothing extra.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<Usage>,
    },
    /// Ends the turn now.
    End {
        /// Why; `end_turn` when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_reason: Option<StopReason>,
        /// Final usage (trimmed to the capabilities).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<Usage>,
    },
    /// Ends the turn with stop reason `error`.
    Fail {
        /// What went wrong.
        message: String,
    },
    /// The harness dies: sends `fatal` (a `crashed` error) mid-turn. The
    /// session is dead afterwards.
    Fatal {
        /// What happened.
        message: String,
    },
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// How a prompt chose its script.
#[derive(Debug, Clone, PartialEq)]
pub enum Selection {
    /// `script: <name>` on the first line.
    Named(String),
    /// `script-json:` followed by a script as JSON (the rest of the text).
    Inline(Script),
    /// The JSON after `script-json:` did not parse.
    Invalid(String),
    /// Nothing selected: the agent's default script applies.
    Default,
}

/// The first-line marker that names a script.
pub const SCRIPT_MARKER: &str = "script:";
/// The marker that starts an inline JSON script.
pub const SCRIPT_JSON_MARKER: &str = "script-json:";

/// Splits a prompt into its script selection and the rest of the prompt.
///
/// - First line `script: <name>`: the named script; the prompt is the text
///   after that line.
/// - Text starting with `script-json:`: everything after the marker is a
///   JSON [`Script`]; the prompt is empty.
/// - Anything else: [`Selection::Default`] and the whole text.
///
/// Leading whitespace before the marker is ignored.
pub fn select(text: &str) -> (Selection, String) {
    let trimmed = text.trim_start();
    if let Some(json) = trimmed.strip_prefix(SCRIPT_JSON_MARKER) {
        return match serde_json::from_str::<Script>(json) {
            Ok(s) => (Selection::Inline(s), String::new()),
            Err(e) => (Selection::Invalid(e.to_string()), String::new()),
        };
    }
    if let Some(rest) = trimmed.strip_prefix(SCRIPT_MARKER) {
        let (name, prompt) = rest.split_once('\n').unwrap_or((rest, ""));
        return (
            Selection::Named(name.trim().to_owned()),
            prompt.trim_start_matches(['\n', '\r']).to_owned(),
        );
    }
    (Selection::Default, text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_by_first_line() {
        assert_eq!(
            select("script: permission\nplease run ls"),
            (
                Selection::Named("permission".into()),
                "please run ls".into()
            )
        );
        assert_eq!(
            select("  script:plain"),
            (Selection::Named("plain".into()), String::new())
        );
        assert_eq!(select("hello"), (Selection::Default, "hello".into()));
        let (sel, _) = select(r#"script-json: {"steps": [{"op": "message", "text": "hi"}]}"#);
        assert!(matches!(sel, Selection::Inline(s) if s.steps.len() == 1));
        let (sel, _) = select("script-json: {");
        assert!(matches!(sel, Selection::Invalid(_)));
    }

    #[test]
    fn steps_round_trip_as_json() {
        let script = Script {
            description: "d".into(),
            requires: vec!["plan".into()],
            steps: vec![
                Step::Sleep { ms: 5 },
                Step::WaitForInterrupt,
                Step::End {
                    stop_reason: Some(StopReason::Refusal),
                    usage: None,
                },
            ],
        };
        let json = serde_json::to_string(&script).unwrap();
        assert!(json.contains(r#""op":"wait_for_interrupt""#));
        assert_eq!(serde_json::from_str::<Script>(&json).unwrap(), script);
    }
}
