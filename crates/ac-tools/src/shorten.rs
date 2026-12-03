//! Shortening large output to its head and tail.
//!
//! Tool content blocks carry `truncated: true` when shortened (protocol.md
//! section 5). The text the model sees gets a marker line in the middle so it
//! knows something was left out.

/// A string after shortening.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortened {
    /// The head, a marker line, and the tail; or the whole text.
    pub text: String,
    /// True when something was left out.
    pub truncated: bool,
}

/// The marker put between head and tail.
pub fn marker(omitted_bytes: usize) -> String {
    format!("\n[... {omitted_bytes} bytes omitted ...]\n")
}

/// Keep at most about `max_bytes` of `text`: half from the start, half from
/// the end, cut at character boundaries, with a marker between. Text within
/// the limit is returned unchanged.
pub fn shorten(text: &str, max_bytes: usize) -> Shortened {
    if text.len() <= max_bytes {
        return Shortened {
            text: text.to_owned(),
            truncated: false,
        };
    }
    let head_end = floor_boundary(text, max_bytes / 2);
    let tail_start = ceil_boundary(text, text.len() - (max_bytes - max_bytes / 2));
    let tail_start = tail_start.max(head_end);
    let omitted = tail_start - head_end;
    let mut out = String::with_capacity(max_bytes + 48);
    out.push_str(&text[..head_end]);
    out.push_str(&marker(omitted));
    out.push_str(&text[tail_start..]);
    Shortened {
        text: out,
        truncated: true,
    }
}

/// The largest char boundary at or below `i`.
pub(crate) fn floor_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// The smallest char boundary at or above `i`.
pub(crate) fn ceil_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Collects streamed output while holding at most about `max_bytes` of it:
/// the first half verbatim and a rolling window of the last half.
#[derive(Debug, Clone)]
pub struct HeadTail {
    max_bytes: usize,
    head: String,
    tail: String,
    total: usize,
}

impl HeadTail {
    /// An empty collector keeping about `max_bytes`.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            head: String::new(),
            tail: String::new(),
            total: 0,
        }
    }

    /// Append a chunk.
    pub fn push(&mut self, chunk: &str) {
        self.total += chunk.len();
        let head_cap = self.max_bytes / 2;
        let mut rest = chunk;
        if self.head.len() < head_cap && self.tail.is_empty() {
            let room = head_cap - self.head.len();
            let cut = floor_boundary(rest, room);
            // A character straddling the limit goes to the tail.
            self.head.push_str(&rest[..cut]);
            rest = &rest[cut..];
        }
        if rest.is_empty() {
            return;
        }
        self.tail.push_str(rest);
        let tail_cap = self.max_bytes - head_cap;
        // Trim lazily so that pushing many small chunks stays linear.
        if self.tail.len() > tail_cap.saturating_mul(2).max(1024) {
            self.trim_tail(tail_cap);
        }
    }

    fn trim_tail(&mut self, tail_cap: usize) {
        if self.tail.len() > tail_cap {
            let start = ceil_boundary(&self.tail, self.tail.len() - tail_cap);
            self.tail.drain(..start);
        }
    }

    /// Bytes pushed so far.
    pub fn total_bytes(&self) -> usize {
        self.total
    }

    /// The collected text, shortened if more than `max_bytes` was pushed.
    pub fn finish(mut self) -> Shortened {
        let tail_cap = self.max_bytes - self.max_bytes / 2;
        self.trim_tail(tail_cap);
        let kept = self.head.len() + self.tail.len();
        if kept == self.total {
            self.head.push_str(&self.tail);
            return Shortened {
                text: self.head,
                truncated: false,
            };
        }
        let mut text = self.head;
        text.push_str(&marker(self.total - kept));
        text.push_str(&self.tail);
        Shortened {
            text,
            truncated: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_unchanged() {
        let s = shorten("hello", 10);
        assert_eq!(s.text, "hello");
        assert!(!s.truncated);
    }

    #[test]
    fn long_text_keeps_head_and_tail() {
        let text = format!("{}{}", "a".repeat(100), "b".repeat(100));
        let s = shorten(&text, 20);
        assert!(s.truncated);
        assert!(s.text.starts_with("aaaaaaaaaa\n[... 180 bytes omitted"));
        assert!(s.text.ends_with("bbbbbbbbbb"));
    }

    #[test]
    fn cuts_at_char_boundaries() {
        let text = "é".repeat(100);
        let s = shorten(&text, 11);
        assert!(s.truncated);
        assert!(s.text.starts_with("éé\n"));
    }

    #[test]
    fn head_tail_matches_shorten_for_small_input() {
        let mut h = HeadTail::new(100);
        h.push("abc");
        h.push("def");
        let s = h.finish();
        assert_eq!(s.text, "abcdef");
        assert!(!s.truncated);
    }

    #[test]
    fn head_tail_keeps_bounded_memory() {
        let mut h = HeadTail::new(100);
        for i in 0..10_000 {
            h.push(&format!("line {i}\n"));
        }
        assert!(h.tail.len() <= 2048);
        let total = h.total_bytes();
        let s = h.finish();
        assert!(s.truncated);
        assert!(s.text.starts_with("line 0\nline 1\n"));
        assert!(s.text.ends_with("line 9999\n"));
        assert!(s.text.len() < 200);
        assert!(s.text.contains(&format!("{} bytes omitted", total - 100)));
    }
}
