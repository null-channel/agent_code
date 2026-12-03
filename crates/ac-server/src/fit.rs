//! Keeping items and messages under the frame limit: shortening oversized
//! content (head and tail kept), measuring JSON, splitting deltas.

use ac_protocol::framing::MAX_MESSAGE_BYTES;
use ac_protocol::methods::{FileDiff, FsEncoding, FsReadResult, FsSearchResult};
use ac_protocol::model::{ContentBlock, Item, ItemBody, RequestBody, ToolContent};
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

fn shorten_strings(v: &mut serde_json::Value, cap: usize) {
    match v {
        serde_json::Value::String(s) => {
            shorten(s, cap);
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(|x| shorten_strings(x, cap)),
        serde_json::Value::Object(o) => o.values_mut().for_each(|x| shorten_strings(x, cap)),
        _ => {}
    }
}

/// Shortens the long strings of a request body (titles, descriptions,
/// question text) until its JSON is about `cap` bytes. Short strings such
/// as option ids are never touched (each string keeps at least 256 bytes).
pub(crate) fn fit_request_body(body: &mut RequestBody, cap: usize) {
    if json_len(body) <= cap as u64 {
        return;
    }
    let Ok(mut v) = serde_json::to_value(&*body) else {
        return;
    };
    let mut each = cap / 2;
    loop {
        shorten_strings(&mut v, each.max(256));
        if json_len(&v) <= cap as u64 || each <= 256 {
            break;
        }
        each /= 2;
    }
    match serde_json::from_value(v) {
        Ok(b) => *body = b,
        Err(e) => tracing::warn!(error = %e, "could not shorten a request body"),
    }
}

/// The text left in a diff that did not fit in a `workspace/diff` result.
pub(crate) const DIFF_OMITTED: &str =
    "[diff omitted: the result is too large; ask for this path alone]\n";

/// The bytes a string takes inside a JSON string literal (without the
/// quotes), as `serde_json` escapes it: quote, backslash and control
/// characters take more than one byte.
fn escaped_char_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\u{08}' | '\u{0c}' | '\n' | '\r' | '\t' => 2,
        c if (c as u32) < 0x20 => 6,
        c => c.len_utf8(),
    }
}

/// [`escaped_char_len`] summed over a string.
pub(crate) fn escaped_len(s: &str) -> usize {
    s.chars().map(escaped_char_len).sum()
}

/// The longest prefix of `s`, cut at a character boundary, whose escaped
/// JSON form is at most `cap` bytes.
fn escaped_prefix(s: &str, cap: usize) -> usize {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += escaped_char_len(c);
        if used > cap {
            return i;
        }
    }
    s.len()
}

/// Bounds a `workspace/diff` result to about `cap` bytes of JSON, file by
/// file: the file that crosses the bound is shortened, later files keep
/// their path and counts but not their text. Sizes are measured escaped, so
/// text full of quotes or control characters cannot grow past the bound
/// when encoded.
pub(crate) fn fit_diffs(files: &mut [FileDiff], cap: usize) {
    let mut used: usize = 0;
    for f in files.iter_mut() {
        let room = cap.saturating_sub(used);
        if escaped_len(&f.unified) > room {
            let mut fitted = None;
            let mut c = room;
            while c > 1024 {
                let mut s = f.unified.clone();
                shorten(&mut s, c);
                if escaped_len(&s) <= room {
                    fitted = Some(s);
                    break;
                }
                c /= 2;
            }
            f.unified = fitted.unwrap_or_else(|| DIFF_OMITTED.to_owned());
        }
        used = used.saturating_add(escaped_len(&f.unified) + escaped_len(&f.path) + 128);
    }
}

/// Bounds `fs/read` content to `cap` bytes, marking it `truncated`. Base64
/// content is cut on a 4-byte boundary, text on a character boundary and so
/// that its escaped JSON form is at most `cap` bytes too.
pub(crate) fn fit_read(r: &mut FsReadResult, cap: usize) {
    let cut = match r.encoding {
        FsEncoding::Base64 => {
            if r.content.len() <= cap {
                return;
            }
            cap - cap % 4
        }
        _ => {
            let cut = escaped_prefix(&r.content, cap);
            if cut == r.content.len() {
                return;
            }
            cut
        }
    };
    r.content.truncate(cut);
    r.truncated = true;
}

/// The largest result one response may carry.
pub(crate) const MAX_RESULT_BYTES: u64 = MAX_MESSAGE_BYTES as u64 - ENVELOPE_RESERVE;

/// True when `v` fits in one response.
pub(crate) fn fits_in_response<T: Serialize + ?Sized>(v: &T) -> bool {
    json_len(v) <= MAX_RESULT_BYTES
}

/// Keeps the `fs/search` matches that fit in one response (best first, so
/// the leading ones), marking the result `truncated` when any were left
/// out.
pub(crate) fn fit_search(r: &mut FsSearchResult) {
    if fits_in_response(r) {
        return;
    }
    // Room for the envelope of the result itself.
    let mut used: u64 = 64;
    let keep = r
        .matches
        .iter()
        .take_while(|m| {
            used += json_len(*m) + 1;
            used <= MAX_RESULT_BYTES
        })
        .count();
    r.matches.truncate(keep);
    r.truncated = true;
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

    fn read_result(content: String) -> FsReadResult {
        FsReadResult {
            path: "a".to_owned(),
            size: content.len() as u64,
            content,
            encoding: FsEncoding::Utf8,
            truncated: false,
        }
    }

    #[test]
    fn read_is_bounded_after_json_escaping() {
        // Control characters take six bytes each once escaped.
        let mut r = read_result("\u{1}".repeat(10_000));
        fit_read(&mut r, 4096);
        assert!(r.truncated);
        assert!(json_len(&r.content) <= 4096 + 2, "{}", json_len(&r.content));
        let mut r = read_result("\"".repeat(10_000));
        fit_read(&mut r, 4096);
        assert!(json_len(&r.content) <= 4096 + 2);
        let mut small = read_result("short".to_owned());
        fit_read(&mut small, 4096);
        assert!(!small.truncated);
    }

    #[test]
    fn diffs_are_bounded_after_json_escaping() {
        let file = |p: &str| FileDiff {
            path: p.to_owned(),
            old_path: None,
            change: ac_protocol::methods::FileChange::Modified,
            unified: "+\u{1}\u{2}\"\n".repeat(5_000),
            added: 5_000,
            removed: 0,
            binary: false,
        };
        let mut files = vec![file("a"), file("b"), file("c")];
        fit_diffs(&mut files, 16 * 1024);
        let total: u64 = files.iter().map(|f| json_len(&f.unified)).sum();
        assert!(total <= 16 * 1024 + 3 * 256, "{total}");
        assert_eq!(files[2].unified, DIFF_OMITTED);
        assert_eq!(files[2].added, 5_000);
    }
}
