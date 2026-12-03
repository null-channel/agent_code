//! Compaction (agents.md section 8.4).
//!
//! Before each request the loop estimates the request's size: the token
//! count the provider reported for the previous request plus a rough count
//! (four characters a token, a flat amount per image) of what was appended
//! since, or a rough count of everything when there is no report yet. When
//! it exceeds the budget, the oldest turns are summarised by the model and
//! the conversation continues from a new history: one user message holding
//! the summary, then the most recent turns verbatim (cut only at the start
//! of a user turn, so tool calls and their results stay together). The old
//! history is never edited; for a session it stays on disk as an earlier
//! generation, which rewind and fork still use. A `compaction` notice tells
//! the person.
//!
//! The budget is `limits.context_tokens` when set, otherwise 90% of the
//! model's context window less the output reserve. With neither known, the
//! loop does not compact.

use ac_llm::{ContentBlock, Message, ToolResultContent};
use ac_protocol::model::{NoticeCode, NoticeLevel};
use futures::StreamExt as _;

use crate::agent_loop::{Loop, message_text};
use crate::toolset::ToolSet;

/// Tokens counted for one image.
const IMAGE_TOKENS: u64 = 1600;

const SUMMARY_PROMPT: &str = "The conversation above is getting too long for the context \
window and will be replaced by a summary. Write that summary now, for yourself to continue \
from: the task and the person's requests, decisions made, files read and changed, commands \
run and their results, what is done, what is left, and anything else you will need. Be \
specific (paths, names, numbers). Do not call any tools; answer with the summary only.";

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
        let reserve = u64::from(self.max_output().await);
        ctx.map(|c| c.saturating_sub(reserve) * 9 / 10)
    }

    fn estimate_request(&self, history: &[Message], tools: &ToolSet) -> u64 {
        match self.last_size {
            Some((len, tokens)) if len <= history.len() => tokens + estimate(&history[len..]),
            _ => {
                let tools_chars: usize = tools
                    .definitions()
                    .iter()
                    .map(|t| t.name.len() + t.description.len() + t.input_schema.to_string().len())
                    .sum();
                estimate(history) + ((self.system.len() + tools_chars) as u64).div_ceil(4)
            }
        }
    }

    /// Compacts when the next request would exceed the budget (or when a
    /// compaction was forced).
    pub(crate) async fn maybe_compact(&mut self, tools: &ToolSet) {
        let history = self.history();
        let forced = std::mem::take(&mut self.force_compact);
        if !forced {
            let Some(budget) = self.budget().await else {
                return;
            };
            if self.estimate_request(&history, tools) <= budget {
                return;
            }
        }
        let starts: Vec<usize> = history
            .iter()
            .enumerate()
            .filter(|(_, m)| Self::is_user_turn_start(m))
            .map(|(i, _)| i)
            .collect();
        let keep = self.core.settings.limits.keep_recent_turns.max(1);
        let split = if starts.len() > keep {
            starts[starts.len() - keep]
        } else {
            match starts.last() {
                Some(&s) if s > 0 => s,
                _ => return,
            }
        };
        let Some(summary) = self.summarise(&history[..split], tools).await else {
            return;
        };
        let mut new_history = vec![Message::user_text(format!(
            "<summary>\nThe earlier part of this conversation was replaced by this summary:\n\n\
             {summary}\n</summary>"
        ))];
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
        let resolved = self.core.driver.registry.resolve(&self.model).ok()?;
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

#[cfg(test)]
mod tests {
    use super::*;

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
