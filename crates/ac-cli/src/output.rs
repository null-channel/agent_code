//! Output: plain tables and sentences by default, JSON with `--json`.
//!
//! Much of what the commands print came from somewhere else: an agent's
//! messages, a tool's output, request and session titles another client
//! set, model names, paths. Printed raw to a terminal, such text can move
//! the cursor, clear the screen, retitle the window, hide text, plant
//! hyperlinks or write the clipboard. [`inert`] is the one function that
//! makes it harmless and visible, and every print path goes through it by
//! way of [`for_terminal`]: on a terminal, control characters, escape
//! sequences and bidirectional overrides are shown as `\u001b`-style
//! escapes; when the output is a pipe or a file the bytes pass through
//! unchanged.
//!
//! The escapes are valid JSON string escapes too, so pretty JSON shown on a
//! terminal stays valid JSON that decodes to exactly the original text.

use std::borrow::Cow;
use std::io::{IsTerminal, Write};

use serde::Serialize;

use crate::error::CliResult;

/// What [`inert`] does with line breaks and tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lines {
    /// Keep `\n` and `\t` as they are: running text.
    Keep,
    /// Show them as `\n` and `\t` too: one table cell or one line.
    Escape,
}

/// True for a character that must not reach a terminal as it is.
fn unsafe_char(c: char, lines: Lines) -> bool {
    match c {
        '\n' | '\t' => lines == Lines::Escape,
        // C0 controls (ESC, BEL, CR, backspace...), DEL and C1 controls
        // (U+0080 to U+009F, which include the 8-bit CSI and OSC).
        '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' => true,
        // Bidirectional marks, embeddings, overrides and isolates, which
        // reorder what is shown, and the Unicode line separators.
        '\u{061c}'
        | '\u{200e}'
        | '\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2066}'..='\u{2069}'
        | '\u{2028}'
        | '\u{2029}' => true,
        _ => false,
    }
}

/// `text` with every control character, escape sequence introducer and
/// bidirectional override made inert and visible: `\n`, `\t` and `\r` by
/// name, everything else as `\uXXXX` (so ESC shows as `\u001b`). Text
/// without such characters is returned as it is.
pub fn inert(text: &str, lines: Lines) -> Cow<'_, str> {
    if !text.chars().any(|c| unsafe_char(c, lines)) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if !unsafe_char(c, lines) {
            out.push(c);
            continue;
        }
        match c {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push_str(&format!("\\u{:04x}", u32::from(c))),
        }
    }
    Cow::Owned(out)
}

/// `text` as it may be written to an output that is a terminal or not:
/// made [`inert`] for a terminal, unchanged otherwise.
pub fn for_terminal(text: &str, terminal: bool, lines: Lines) -> Cow<'_, str> {
    if terminal {
        inert(text, lines)
    } else {
        Cow::Borrowed(text)
    }
}

/// True when stdout is a terminal.
pub fn stdout_is_terminal() -> bool {
    std::io::stdout().is_terminal()
}

/// True when stderr is a terminal.
pub fn stderr_is_terminal() -> bool {
    std::io::stderr().is_terminal()
}

/// Prints a value as pretty JSON followed by a newline.
pub fn print_json<T: Serialize + ?Sized>(value: &T) -> CliResult {
    let text = serde_json::to_string_pretty(value)?;
    println_out(&text)
}

/// Writes text to stdout, made inert when stdout is a terminal. A closed
/// stdout (`| head`) is not an error.
pub fn print_out(text: &str) -> CliResult {
    let text = for_terminal(text, stdout_is_terminal(), Lines::Keep);
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        other => Ok(other?),
    }
}

/// Prints one line to stdout, made inert when stdout is a terminal. A
/// closed stdout (`| head`) is not an error.
pub fn println_out(text: &str) -> CliResult {
    print_out(&format!("{text}\n"))
}

/// Prints one line to stderr, made inert when stderr is a terminal.
pub fn eprintln_err(text: &str) {
    let text = for_terminal(text, stderr_is_terminal(), Lines::Keep);
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{text}").and_then(|()| err.flush());
}

/// A plain-text table: a header row and aligned columns, two spaces apart.
#[derive(Debug, Clone, Default)]
pub struct Table {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Table {
    /// A table with these column headings.
    pub fn new<I, S>(header: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            header: header.into_iter().map(Into::into).collect(),
            rows: Vec::new(),
        }
    }

    /// Adds a row.
    pub fn row<I, S>(&mut self, cells: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.rows.push(cells.into_iter().map(Into::into).collect());
    }

    /// True when there are no rows.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The table as text, without a trailing newline. For a terminal every
    /// cell is made [`inert`] on one line, so a cell can neither reach the
    /// terminal's controls nor start a row of its own.
    pub fn render(&self, terminal: bool) -> String {
        let cols = self.header.len();
        let cell = |c: &String| for_terminal(c, terminal, Lines::Escape).into_owned();
        let header: Vec<String> = self.header.iter().map(cell).collect();
        let rows: Vec<Vec<String>> = self
            .rows
            .iter()
            .map(|r| r.iter().map(cell).collect())
            .collect();
        let mut widths: Vec<usize> = header.iter().map(|h| h.chars().count()).collect();
        for r in &rows {
            for (i, c) in r.iter().enumerate().take(cols) {
                widths[i] = widths[i].max(c.chars().count());
            }
        }
        let line = |cells: &[String]| {
            let mut s = String::new();
            for (i, c) in cells.iter().enumerate().take(cols) {
                if i + 1 == cols {
                    s.push_str(c);
                } else {
                    s.push_str(c);
                    let pad = widths[i] - c.chars().count() + 2;
                    s.extend(std::iter::repeat_n(' ', pad));
                }
            }
            s.trim_end().to_owned()
        };
        let mut out = vec![line(&header)];
        out.extend(rows.iter().map(|r| line(r)));
        out.join("\n")
    }

    /// Prints the table, or `empty` when there are no rows.
    pub fn print_or(&self, empty: &str) -> CliResult {
        if self.is_empty() {
            println_out(empty)
        } else {
            println_out(&self.render(stdout_is_terminal()))
        }
    }
}

/// Shortens text to `max` characters with an ellipsis.
pub fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The security review's agent message (SEC-C-3).
    const MESSAGE: &str =
        "hello \u{1b}]0;PWNED-TITLE\u{7}\u{1b}[2J\u{1b}[Hfake clean screen\u{1b}[8mhidden\u{1b}[0m";
    /// The security review's permission title.
    const TITLE: &str = "Read README\u{1b}[2K\r\u{1b}[1A";

    fn has_controls(s: &str) -> bool {
        s.chars().any(|c| unsafe_char(c, Lines::Keep))
    }

    #[test]
    fn aligns_columns() {
        let mut t = Table::new(["ID", "NAME"]);
        t.row(["a", "first"]);
        t.row(["longer", "x"]);
        assert_eq!(t.render(false), "ID      NAME\na       first\nlonger  x");
        assert_eq!(t.render(true), "ID      NAME\na       first\nlonger  x");
    }

    #[test]
    fn shortens_with_ellipsis() {
        assert_eq!(shorten("abcdef", 4), "abc…");
        assert_eq!(shorten("abc", 4), "abc");
    }

    #[test]
    fn the_reviewers_message_is_made_inert_and_visible() {
        let shown = inert(MESSAGE, Lines::Keep);
        assert!(!shown.contains('\u{1b}'), "{shown:?}");
        assert!(!shown.contains('\u{7}'), "{shown:?}");
        assert!(!has_controls(&shown));
        assert_eq!(
            shown,
            "hello \\u001b]0;PWNED-TITLE\\u0007\\u001b[2J\\u001b[Hfake clean screen\\u001b[8mhidden\\u001b[0m"
        );
        let title = inert(TITLE, Lines::Escape);
        assert_eq!(title, "Read README\\u001b[2K\\r\\u001b[1A");
    }

    #[test]
    fn c1_controls_del_and_bidi_overrides_are_shown() {
        // 8-bit CSI and OSC, DEL, right-to-left override, isolates.
        let s = "a\u{9b}2Jb\u{9d}0;x\u{9c}c\u{7f}d\u{202e}evil\u{2066}e\u{2069}";
        let shown = inert(s, Lines::Keep);
        assert!(!has_controls(&shown), "{shown:?}");
        assert_eq!(
            shown,
            "a\\u009b2Jb\\u009d0;x\\u009cc\\u007fd\\u202eevil\\u2066e\\u2069"
        );
    }

    #[test]
    fn lines_are_kept_in_text_and_escaped_in_cells() {
        assert_eq!(inert("a\nb\tc", Lines::Keep), "a\nb\tc");
        assert_eq!(inert("a\nb\tc", Lines::Escape), "a\\nb\\tc");
        assert!(matches!(
            inert("plain ✓ text", Lines::Keep),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn nothing_changes_when_the_output_is_not_a_terminal() {
        assert_eq!(for_terminal(MESSAGE, false, Lines::Keep), MESSAGE);
        let mut t = Table::new(["TITLE"]);
        t.row([TITLE]);
        assert_eq!(t.render(false), format!("TITLE\n{TITLE}"));
    }

    #[test]
    fn a_table_cell_cannot_reach_the_terminal_or_add_a_row() {
        let mut t = Table::new(["ID", "TITLE"]);
        t.row(["s1", "fine\nfake-id  forged row"]);
        t.row(["s2", MESSAGE]);
        let shown = t.render(true);
        assert_eq!(shown.lines().count(), 3, "{shown}");
        assert!(!has_controls(&shown.replace('\n', "")), "{shown:?}");
    }

    #[test]
    fn json_shown_on_a_terminal_stays_json_with_the_same_text() {
        let value = serde_json::json!({"text": format!("{MESSAGE}\u{9b}\u{202e}")});
        let pretty = serde_json::to_string_pretty(&value).unwrap();
        let shown = inert(&pretty, Lines::Keep);
        assert!(!has_controls(&shown.replace('\n', "")), "{shown:?}");
        let back: serde_json::Value = serde_json::from_str(&shown).unwrap();
        assert_eq!(back, value);
    }
}
