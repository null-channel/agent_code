//! Keeping items and messages under the frame limit: shortening oversized
//! content (head and tail kept), measuring JSON, splitting deltas.

use ac_protocol::framing::MAX_MESSAGE_BYTES;
use ac_protocol::model::{ContentBlock, Item, ItemBody, ToolContent};
use serde::Serialize;

/// The largest item an event may carry, leaving room for the envelope.
pub(crate) const MAX_ITEM_BYTES: u64 = (MAX_MESSAGE_BYTES - 64 * 1024) as u64;

/// The largest text one `item.delta` carries; longer deltas are split.
pub(crate) const MAX_DELTA_BYTES: usize = 1024 * 1024;

/// Room kept for the JSON-RPC envelope around a result.
pub(crate) const ENVELOPE_RESERVE: u64 = 16 * 1024;

/// How much content an item may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FitLimits {
    /// One tool content block.
    pub tool: usize,
    /// Message and reasoning text.
    pub text: usize,
}

/// The JSON size of a value in bytes (0 if it cannot be serialised, which
/// does not happen for protocol types).
pub(crate) fn json_len<T: Serialize + ?Sized>(v: &T) -> u64 {
    serde_json::to_vec(v).map_or(0, |b| b.len() as u64)
}

fn floor_boundary(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_boundary(s: &str, mut i: usize) -> usize {
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Shortens `s` to about `cap` bytes, keeping the head and the tail with a
/// marker between them. Returns `true` when it shortened.
pub(crate) fn shorten(s: &mut String, cap: usize) -> bool {
    if s.len() <= cap {
        return false;
    }
    let half = cap / 2;
    let head_end = floor_boundary(s, half);
    let tail_start = ceil_boundary(s, s.len() - half);
    let omitted = tail_start - head_end;
    let mut out = String::with_capacity(cap + 64);
    out.push_str(&s[..head_end]);
    out.push_str(&format!("\n[... {omitted} bytes omitted ...]\n"));
    out.push_str(&s[tail_start..]);
    *s = out;
    true
}

/// Shortens oversized content of an item body in place. Tool content blocks
/// get `truncated: true`; message and reasoning text gets a marker only (it
/// has no flag).
pub(crate) fn fit_body(body: &mut ItemBody, limits: FitLimits) {
    match body {
        ItemBody::AgentMessage(m) => {
            shorten(&mut m.text, limits.text);
        }
        ItemBody::Reasoning(r) => {
            shorten(&mut r.text, limits.text);
        }
        ItemBody::ToolCall(t) => {
            for block in &mut t.content {
                match block {
                    ToolContent::Text(x) => {
                        x.truncated |= shorten(&mut x.text, limits.tool);
                    }
                    ToolContent::Diff(d) => {
                        d.truncated |= shorten(&mut d.unified, limits.tool);
                    }
                    ToolContent::Terminal(term) => {
                        term.truncated |= shorten(&mut term.output, limits.tool);
                    }
                    ToolContent::Unknown(_) => {}
                }
            }
            if let Some(input) = &t.input
                && json_len(input) > limits.tool as u64
            {
                let mut text = input.to_string();
                shorten(&mut text, limits.tool);
                t.input = Some(serde_json::Value::String(text));
            }
        }
        _ => {}
    }
}

/// Shortens the text a person sent (only ever for sending: the stored
/// message keeps it all).
fn fit_user_text(body: &mut ItemBody, cap: usize) {
    if let ItemBody::UserMessage(m) = body {
        for block in &mut m.content {
            match block {
                ContentBlock::Text(t) => {
                    shorten(&mut t.text, cap);
                }
                ContentBlock::Selection(t) => {
                    shorten(&mut t.text, cap);
                }
                _ => {}
            }
        }
    }
}

/// Shrinks an item's content until its JSON is at most `max` bytes (or
/// nothing more can be shortened).
pub(crate) fn fit_to(item: &mut Item, limits: FitLimits, max: u64) {
    fit_body(&mut item.body, limits);
    let mut l = limits;
    while json_len(item) > max && (l.tool > 1024 || l.text > 1024) {
        l = FitLimits {
            tool: (l.tool / 2).max(1024),
            text: (l.text / 2).max(1024),
        };
        fit_body(&mut item.body, l);
        fit_user_text(&mut item.body, l.text);
    }
}

/// A copy of an item for sending: image data left out, content fitted, and
/// small enough for one message.
pub(crate) fn for_wire(item: &Item, limits: FitLimits) -> Item {
    let mut out = item.clone();
    out.elide_image_data();
    fit_to(&mut out, limits, MAX_ITEM_BYTES);
    out
}

/// An item for `session/item`: complete when it fits in one message;
/// otherwise image data is left out first, then content is shortened, so
/// the response never exceeds the frame limit.
pub(crate) fn for_item_response(mut item: Item, limits: FitLimits) -> Item {
    if json_len(&item) <= MAX_ITEM_BYTES {
        return item;
    }
    item.elide_image_data();
    if json_len(&item) <= MAX_ITEM_BYTES {
        return item;
    }
    fit_to(&mut item, limits, MAX_ITEM_BYTES);
    item
}

/// Splits delta text into pieces of at most `max` bytes at character
/// boundaries.
pub(crate) fn split_text(text: &str, max: usize) -> Vec<&str> {
    if text.len() <= max {
        return vec![text];
    }
    let mut out = Vec::new();
    let mut rest = text;
    while rest.len() > max {
        let mut cut = floor_boundary(rest, max);
        if cut == 0 {
            cut = ceil_boundary(rest, 1);
        }
        out.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorten_keeps_head_and_tail() {
        let mut s = "a".repeat(100) + &"b".repeat(100);
        assert!(shorten(&mut s, 50));
        assert!(s.starts_with("aaaa"));
        assert!(s.ends_with("bbbb"));
        assert!(s.contains("omitted"));
        let mut short = "abc".to_owned();
        assert!(!shorten(&mut short, 50));
    }

    #[test]
    fn split_respects_char_boundaries() {
        let text = "é".repeat(10);
        let parts = split_text(&text, 3);
        assert_eq!(parts.concat(), text);
        assert!(parts.iter().all(|p| p.len() <= 3));
    }
}
