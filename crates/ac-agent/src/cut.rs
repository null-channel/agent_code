//! Where compaction cuts a history.
//!
//! A cut at index `i` summarises `history[..i]` and keeps `history[i..]`
//! verbatim after the summary message. A cut is valid when every tool call
//! before it has its result before it (so the kept part never answers a
//! call it does not hold) and the kept part starts either at a user turn
//! start or at an assistant message (so the summary, a user message, is
//! followed by a message the providers accept there). Whole messages move:
//! an assistant message, with any reasoning a provider must see unchanged,
//! is either kept as it is or summarised, never edited.
//!
//! The preferred cut keeps the last `keep_turns` turns. When those do not
//! fit `tail_budget` (or there is no earlier turn to summarise, as in one
//! long turn of tool calls), the cut moves inside a turn: to the earliest
//! assistant message after the preferred cut whose tail fits, or failing
//! that to the last one, which keeps only the latest exchange.

use std::collections::HashSet;

use ac_llm::{ContentBlock, Message, Role};

use crate::compact::estimate;

/// A chosen cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cut {
    pub index: usize,
    /// The cut falls inside a turn: the turn's own request is summarised
    /// and must be restated after the summary.
    pub inside_turn: bool,
}

/// A user message that starts a turn (or carries steering on its own):
/// no tool results in it.
pub(crate) fn is_user_turn_start(m: &Message) -> bool {
    m.role == Role::User
        && !m
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
}

/// `valid[i]`: every tool call in `history[..i]` has its result there.
fn complete_prefixes(history: &[Message]) -> Vec<bool> {
    let mut open: HashSet<&str> = HashSet::new();
    let mut valid = Vec::with_capacity(history.len() + 1);
    valid.push(true);
    for m in history {
        for b in &m.content {
            match b {
                ContentBlock::ToolCall { id, .. } => {
                    open.insert(id.as_str());
                }
                ContentBlock::ToolResult { call_id, .. } => {
                    open.remove(call_id.as_str());
                }
                _ => {}
            }
        }
        valid.push(open.is_empty());
    }
    valid
}

/// Chooses where to cut, or `None` when nothing can be summarised.
pub(crate) fn choose(history: &[Message], keep_turns: usize, tail_budget: u64) -> Option<Cut> {
    let valid = complete_prefixes(history);
    let starts: Vec<usize> = history
        .iter()
        .enumerate()
        .filter(|(i, m)| *i > 0 && is_user_turn_start(m) && valid[*i])
        .map(|(i, _)| i)
        .collect();
    let turn_starts = history
        .iter()
        .enumerate()
        .filter(|(_, m)| is_user_turn_start(m))
        .count();
    let keep = keep_turns.max(1);
    let preferred = if turn_starts > keep {
        // The start of the `keep`-th turn from the end.
        starts.iter().rev().nth(keep - 1).copied()
    } else {
        starts.last().copied()
    };
    if let Some(p) = preferred
        && estimate(&history[p..]) <= tail_budget
    {
        return Some(Cut {
            index: p,
            inside_turn: false,
        });
    }
    let after = preferred.unwrap_or(0);
    let inside: Vec<usize> = (after + 1..history.len())
        .filter(|&i| {
            history[i].role == Role::Assistant && history[i - 1].role == Role::User && valid[i]
        })
        .collect();
    let index = inside
        .iter()
        .copied()
        .find(|&i| estimate(&history[i..]) <= tail_budget)
        .or_else(|| inside.last().copied());
    match index {
        Some(index) => Some(Cut {
            index,
            inside_turn: true,
        }),
        None => preferred.map(|index| Cut {
            index,
            inside_turn: false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use ac_llm::ToolResultContent;

    use super::*;

    fn user(t: &str) -> Message {
        Message::user_text(t)
    }

    fn calls(id: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: vec![
                ContentBlock::Reasoning {
                    text: "thinking".into(),
                    opaque: None,
                },
                ContentBlock::ToolCall {
                    id: id.into(),
                    name: "read".into(),
                    input: serde_json::json!({"path": "x".repeat(200)}),
                },
            ],
            native: None,
        }
    }

    fn result(id: &str) -> Message {
        Message::user(vec![ContentBlock::ToolResult {
            call_id: id.into(),
            content: vec![ToolResultContent::Text {
                text: "y".repeat(400),
            }],
            is_error: false,
        }])
    }

    fn assistant(t: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Text { text: t.into() }],
            native: None,
        }
    }

    /// One prompt, then `n` call/result exchanges.
    fn long_turn(n: usize) -> Vec<Message> {
        let mut h = vec![user("do the task")];
        for i in 0..n {
            h.push(calls(&format!("c{i}")));
            h.push(result(&format!("c{i}")));
        }
        h
    }

    #[test]
    fn earlier_turns_go_first_when_the_tail_fits() {
        let mut h = vec![user("one"), assistant("ok"), user("two"), assistant("ok")];
        h.extend(long_turn(1));
        let cut = choose(&h, 1, 10_000).unwrap();
        assert_eq!(
            cut,
            Cut {
                index: 4,
                inside_turn: false
            }
        );
        let cut = choose(&h, 2, 10_000).unwrap();
        assert_eq!(cut.index, 2);
    }

    #[test]
    fn one_long_turn_is_cut_inside_at_an_assistant_message() {
        let h = long_turn(10);
        let per_exchange = estimate(&h[1..3]);
        let cut = choose(&h, 2, per_exchange * 3).unwrap();
        assert!(cut.inside_turn);
        assert_eq!(h[cut.index].role, Role::Assistant);
        assert_eq!(cut.index, h.len() - 6, "the last three exchanges are kept");
        // Every call before the cut has its result before it.
        assert!(complete_prefixes(&h)[cut.index]);
    }

    #[test]
    fn a_tiny_budget_keeps_the_latest_exchange() {
        let h = long_turn(4);
        let cut = choose(&h, 2, 1).unwrap();
        assert_eq!(cut.index, h.len() - 2);
        assert!(cut.inside_turn);
    }

    #[test]
    fn never_cuts_between_a_call_and_its_result() {
        // An assistant message whose call is still open (no result yet).
        let mut h = long_turn(2);
        h.push(calls("open"));
        h.push(assistant("odd"));
        let cut = choose(&h, 2, 1).unwrap();
        assert!(complete_prefixes(&h)[cut.index]);
        assert_ne!(cut.index, h.len() - 1);
    }

    #[test]
    fn nothing_to_cut_in_a_lone_prompt() {
        assert_eq!(choose(&[user("hi")], 2, 1), None);
        assert_eq!(choose(&[], 2, 1), None);
    }
}
