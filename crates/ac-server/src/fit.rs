//! Keeping items and messages under the frame limit: shortening oversized
//! content (head and tail kept), measuring JSON, splitting deltas.

use ac_protocol::model::{Item, ItemBody, ToolContent};
use serde::Serialize;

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

/// A copy of an item for sending: content fitted, image data left out.
pub(crate) fn for_wire(item: &Item, limits: FitLimits) -> Item {
    let mut out = item.clone();
    fit_body(&mut out.body, limits);
    out.elide_image_data();
    out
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
