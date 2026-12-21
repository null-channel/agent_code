//! Compaction (agents.md section 8.4).
//!
//! Before each request the loop estimates the request's size: the token
//! count the provider reported for the previous request plus a rough count
//! (four characters a token, a flat amount per image) of what was appended
//! since, or a rough count of everything when there is no report yet. When
//! it exceeds the budget, the older part of the conversation is summarised
//! by the model and the conversation continues from a new history: one user
//! message holding the summary, then the most recent messages verbatim.
//!
//! The cut (see `cut`) prefers the start of a user turn, keeping the last
//! `keep_recent_turns` turns. When those do not fit half the budget, or the
//! conversation is one long turn of tool calls, it cuts inside the turn at
//! an assistant message whose earlier tool calls all have their results;
//! the summary message then restates the turn's own request, so its intent
//! survives, and the same turn goes on. Whole messages are kept or
//! summarised, so reasoning a provider must see unchanged is never edited.
//!
//! The old history is never edited; for a session it stays on disk as an
//! earlier generation, which rewind and fork still use. A `compaction`
//! notice tells the person.
//!
//! The budget is `limits.context_tokens` when set, otherwise 90% of the
//! model's context window less the output reserve. With neither known, the
//! loop compacts only when the provider says the request was too long.

use ac_llm::{ContentBlock, Message, ToolResultContent};
use ac_protocol::model::{NoticeCode, NoticeLevel};
use futures::StreamExt as _;

use crate::agent_loop::{Loop, message_text};
use crate::cut;
use crate::toolset::ToolSet;

/// The most characters of the turn's request restated after a summary.
const TASK_CHARS: usize = 8000;

/// Tokens counted for one image.
const IMAGE_TOKENS: u64 = 1600;

const SUMMARY_PROMPT: &str = "The conversation above is getting too long for the context \
window and will be replaced by a summary. Write that summary now, for yourself to continue \
from: the task and the person's requests, decisions made, files read and changed, commands \
run and their results, what is done, what is left, and anything else you will need. If a \
task is in progress, say exactly where it stands and what the next step is. Be specific \
(paths, names, numbers). Do not call any tools; answer with the summary only.";

fn block_tokens(b: &ContentBlock) -> u64 {
    let chars = match b {
        ContentBlock::Text { text } => text.len(),
        ContentBlock::Image { .. } => return IMAGE_TOKENS,
        ContentBlock::ToolCall { name, input, .. } => name.len() + input.to_string().len(),
        ContentBlock::ToolResult { content, .. } => content
            .iter()
            .map(|c| match c {
                ToolResultContent::Text { text } => text.len(),
                ToolResultContent::Image { .. } => (IMAGE_TOKENS * 4) as usize,
            })
            .sum(),
        ContentBlock::Reasoning { text, opaque } => {
            text.len() + opaque.as_ref().map_or(0, |o| o.payload.get().len())
        }
    };
    (chars as u64).div_ceil(4)
}

/// A rough token count of messages.
pub(crate) fn estimate(messages: &[Message]) -> u64 {
    messages
        .iter()
        .map(|m| 4 + m.content.iter().map(block_tokens).sum::<u64>())
        .sum()
}

impl Loop {
    async fn budget(&self) -> Option<u64> {
        if let Some(b) = self.core.settings.limits.context_tokens {
            return Some(b);
        }
        let (ctx, _) = self.core.driver.limits(&self.model).await;
        let ctx = ctx.or_else(|| {
            self.core
                .settings
                .provider
                .as_ref()
                .map(|_| crate::models::SCOPED_CONTEXT_WINDOW)
        });
        let reserve = u64::from(self.max_output().await);
        ctx.map(|c| c.saturating_sub(reserve) * 9 / 10)
    }

    /// A rough token count of the system prompt and the tool list.
    fn overhead(&self, tools: &ToolSet) -> u64 {
        let tools_chars: usize = tools
            .definitions()
            .iter()
            .map(|t| t.name.len() + t.description.len() + t.input_schema.to_string().len())
            .sum();
        ((self.system.len() + tools_chars) as u64).div_ceil(4)
    }

    fn estimate_request(&self, history: &[Message], tools: &ToolSet) -> u64 {
        match self.last_size {
            Some((len, tokens)) if len <= history.len() => tokens + estimate(&history[len..]),
            _ => estimate(history) + self.overhead(tools),
        }
    }

    /// Compacts when the next request would exceed the budget (or when a
    /// compaction was forced).
    pub(crate) async fn maybe_compact(&mut self, tools: &ToolSet) {
        let history = self.history();
        let forced = std::mem::take(&mut self.force_compact);
        let budget = self.budget().await;
        if !forced {
            let Some(budget) = budget else {
                return;
            };
            if self.estimate_request(&history, tools) <= budget {
                return;
            }
        }
        // The kept messages get half of what the system prompt and tools
        // leave of the budget (and at most half the history, so a forced
        // compaction always makes room); the rest is for the summary and
        // what comes next.
        let room = budget.map_or(u64::MAX, |b| b.saturating_sub(self.overhead(tools)));
        let tail_budget = room.min(estimate(&history)) / 2;
        let keep = self.core.settings.limits.keep_recent_turns;
        let Some(cut) = cut::choose(&history, keep, tail_budget) else {
            return;
        };
        let split = cut.index;
        let Some(summary) = self.summarise(&history[..split], tools).await else {
            return;
        };
        let mut text = format!(
            "<summary>\nThe earlier part of this conversation was replaced by this summary:\n\n\
             {summary}\n</summary>"
        );
        if cut.inside_turn
            && let Some(task) = &self.task
        {
            text.push_str(&format!(
                "\n\n<current-request>\nThe request for the task in progress, as it was \
                 written:\n\n{}\n</current-request>\n\nContinue that task from where the summary \
                 and the messages below leave off.",
                clip(task, TASK_CHARS)
            ));
        }
        let mut new_history = vec![Message::user_text(text)];
        new_history.extend_from_slice(&history[split..]);
        let before = history.len();
        self.replace_history(new_history).await;
        self.last_size = None;
        let text = format!(
            "Older context was summarised to make room ({split} of {before} messages replaced \
             by a summary)."
        );
        self.core
            .notice(
                self.parent.as_deref(),
                NoticeLevel::Info,
                NoticeCode::Compaction,
                text,
            )
            .await;
    }

    /// Asks the model for a summary of `old`. `None` when it fails or is
    /// interrupted (the loop then goes on uncompacted).
    async fn summarise(&self, old: &[Message], tools: &ToolSet) -> Option<String> {
        let resolved = self.core.resolve_model(&self.model).ok()?;
        let mut messages = old.to_vec();
        messages.push(Message::user_text(SUMMARY_PROMPT));
        let mut req = self.request(tools, messages).await;
        req.model = resolved.model.clone();
        let run = async {
            let mut stream = resolved.provider.stream(req).await.ok()?;
            while let Some(ev) = stream.next().await {
                if let ac_llm::StreamEvent::Done { turn } = ev.ok()? {
                    return Some(turn);
                }
            }
            None
        };
        let turn = tokio::select! {
            () = self.cancel.cancelled() => return None,
            t = run => t?,
        };
        self.record_usage(&resolved.model, &turn).await;
        let text = message_text(&turn.message);
        (!text.trim().is_empty()).then_some(text)
    }
}

/// At most `max` characters of `text`, marked when cut.
fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        None => text.to_owned(),
        Some((at, _)) => format!("{}\n[... the rest was cut ...]", &text[..at]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_on_char_boundaries() {
        assert_eq!(clip("héllo", 10), "héllo");
        assert!(clip("héllo", 2).starts_with("hé\n["));
    }

    #[test]
    fn estimates_roughly() {
        let m = vec![
            Message::user_text("a".repeat(400)),
            Message::user(vec![ContentBlock::Image {
                media_type: "image/png".into(),
                data: "x".into(),
            }]),
        ];
        assert_eq!(estimate(&m), 4 + 100 + 4 + IMAGE_TOKENS);
    }
}
