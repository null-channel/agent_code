//! Naming a new session (sessions-and-projects.md section 2).
//!
//! The native loop has no harness that names sessions, so when the first
//! turn of a new session starts (one not resumed, not opened with a title,
//! and with `titles` not `false`), the session asks the model for a title in
//! a request of its own, beside the turn:
//!
//! - the model is `title_model` when set, otherwise the session's model;
//! - the request has [`SYSTEM`] as its system text, the text the person
//!   typed in the first prompt (at most [`PROMPT_CHARS`] characters) as its
//!   one user message, no tools, no effort and an output limit of
//!   [`MAX_OUTPUT`] tokens;
//! - its answer, trimmed, is sent as `session_title` with the request's own
//!   usage (per model, with its estimated cost), so the server records it
//!   as a row of its own. It is never added to the turn's usage.
//!
//! The request never delays or fails the turn: it runs in its own task,
//! gives up after [`TIME_LIMIT`], and any failure (a provider error, an
//! empty answer, a model no provider serves) is only logged. Closing the
//! session stops it.

use std::sync::Arc;
use std::time::Duration;

use ac_llm::{Message, ModelRequest, StreamEvent};
use ac_protocol::model::{ContentBlock, Usage};
use futures::StreamExt as _;
use tokio::task::JoinHandle;

use crate::agent_loop::message_text;
use crate::core::{Core, lock};
use crate::usage::TurnUsage;

/// The title request's system text.
pub(crate) const SYSTEM: &str = "Write a short title, at most six words, for a coding session \
that starts with the message below. Answer with the title only: no quotes, no final full stop.";

/// The title request's output limit, in tokens. A title needs about a
/// dozen. The rest is room for a model that thinks before it answers: a
/// request cannot turn thinking off (`ModelRequest` has no such switch, and
/// the Anthropic provider always asks for adaptive thinking, whose tokens
/// count against this limit), and a limit the thinking alone can use up
/// would leave every title empty.
pub(crate) const MAX_OUTPUT: u32 = 400;

/// The most characters of the first prompt sent.
pub(crate) const PROMPT_CHARS: usize = 2000;

/// How long the title request may take.
pub(crate) const TIME_LIMIT: Duration = Duration::from_secs(20);

/// The text the person typed in a prompt (text blocks only: no files,
/// selections, diagnostics or images), cut to [`PROMPT_CHARS`] characters.
/// `None` when there is none.
pub(crate) fn prompt_text(input: &[ContentBlock]) -> Option<String> {
    let text = input
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text(t) => Some(t.text.trim()),
            _ => None,
        })
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    if text.is_empty() {
        return None;
    }
    Some(match text.char_indices().nth(PROMPT_CHARS) {
        Some((at, _)) => text[..at].to_owned(),
        None => text,
    })
}

/// Starts the title request for the session's first prompt, if the session
/// asks for one and the prompt has text. The caller keeps the task and
/// aborts it when the session closes.
pub(crate) fn start(core: &Arc<Core>, input: &[ContentBlock]) -> Option<JoinHandle<()>> {
    let text = prompt_text(input)?;
    let model = match &core.settings.title_model {
        Some(m) => m.clone(),
        None => core.config().model?,
    };
    Some(tokio::spawn(run(Arc::clone(core), model, text)))
}

async fn run(core: Arc<Core>, model: String, text: String) {
    let session = lock(&core.record).id.clone();
    let why = match tokio::time::timeout(TIME_LIMIT, request(&core, &model, text)).await {
        Ok(Ok((title, usage))) => match core.emitter.session_title(title, Some(usage)).await {
            Ok(()) => return,
            Err(e) => format!("could not be sent: {e}"),
        },
        Ok(Err(why)) => why,
        Err(_) => format!("no answer within {} s", TIME_LIMIT.as_secs()),
    };
    tracing::info!(
        session = %session,
        "the session was not named by model `{model}`: {why}. The agent settings \
         `title_model` (the model to use) and `titles` (`false` turns the request off) \
         control this request"
    );
}

/// Makes the request; returns the title and the request's usage.
async fn request(core: &Core, model: &str, text: String) -> Result<(String, Usage), String> {
    let resolved = core.resolve_model(model).map_err(|e| e.to_string())?;
    let mut req = ModelRequest::new(resolved.model.clone(), vec![Message::user_text(text)]);
    req.system = Some(SYSTEM.to_owned());
    let max_output = if core.settings.provider.is_some() {
        core.settings
            .limits
            .max_output_tokens
            .unwrap_or(MAX_OUTPUT)
            .min(MAX_OUTPUT)
    } else {
        MAX_OUTPUT
    };
    req.max_output_tokens = Some(max_output);
    let mut stream = resolved
        .provider
        .stream(req)
        .await
        .map_err(|e| e.to_string())?;
    let turn = loop {
        match stream.next().await {
            Some(Ok(StreamEvent::Done { turn })) => break turn,
            Some(Ok(_)) => {}
            Some(Err(e)) => return Err(e.to_string()),
            None => return Err("the answer ended early".to_owned()),
        }
    };
    // Named the way the loop names a request's model in a turn's usage.
    let provider = model.split('/').next().unwrap_or_default();
    let served = turn.model.as_deref().unwrap_or(&resolved.model);
    let model_id = format!("{provider}/{served}");
    let cost = core.driver.cost(&model_id, &turn.usage);
    let mut acc = TurnUsage::new();
    acc.add_request(&model_id, &turn.usage, cost, None);
    let mut usage = acc.report();
    // A title request calls no tools; the count belongs to turns.
    usage.tool_calls = None;
    if matches!(turn.stop_reason, ac_llm::StopReason::Refusal { .. }) {
        return Err("the model declined".to_owned());
    }
    let title = message_text(&turn.message).trim().to_owned();
    if title.is_empty() {
        return Err("the answer was empty".to_owned());
    }
    Ok((title, usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_typed_text_and_cuts_it() {
        let input = vec![
            ContentBlock::text("  Fix the parser  "),
            ContentBlock::text(""),
            ContentBlock::text("and its tests"),
        ];
        assert_eq!(
            prompt_text(&input).as_deref(),
            Some("Fix the parser\n\nand its tests")
        );
        assert_eq!(prompt_text(&[ContentBlock::text("  ")]), None);
        assert_eq!(prompt_text(&[]), None);
        let long = "é".repeat(PROMPT_CHARS + 10);
        assert_eq!(
            prompt_text(&[ContentBlock::text(long)]).map(|t| t.chars().count()),
            Some(PROMPT_CHARS)
        );
    }
}
