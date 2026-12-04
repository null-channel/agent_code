//! The rules for automatic session titles (sessions-and-projects.md
//! section 2), as pure functions: the provisional title taken from a
//! prompt, and the tidying of a title an agent sends.
//!
//! Both kinds of text come from outside: a prompt may be pasted, and an
//! agent's title is model output that a repository's files can steer. So a
//! title never carries control characters or characters that reorder text,
//! is never only invisible characters, and the work to make one does not
//! grow with what was sent: only the beginning of the line is looked at.

use ac_protocol::model::ContentBlock;

/// The longest provisional title, in characters (`…` included).
pub(crate) const PROVISIONAL_MAX: usize = 60;
/// The longest title taken from an agent, in characters (`…` included).
pub(crate) const AGENT_MAX: usize = 80;

/// How many characters of a line are looked at. A title keeps at most
/// [`AGENT_MAX`] of them; the rest is room for a label and quotes in front.
const LINE_MAX: usize = 1024;

/// The mark a shortened title ends with.
const ELLIPSIS: char = '…';

/// The provisional title for a prompt: the first line of the person's
/// typed text (text blocks only; files, selections, images and diagnostics
/// are context, not what they typed) that has visible characters, cleaned
/// (see [`clean`]), at most [`PROVISIONAL_MAX`] characters. `None` when the
/// prompt has no text.
pub(crate) fn provisional_title(input: &[ContentBlock]) -> Option<String> {
    let line = input
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text(t) => Some(t.text.as_str()),
            _ => None,
        })
        .flat_map(str::lines)
        .find(|l| has_visible(l))?;
    let line = clean(line);
    has_visible(&line).then(|| shorten(&line, PROVISIONAL_MAX))
}

/// Tidies a title an agent sent: its first line with visible characters,
/// cleaned (see [`clean`]), a leading `Title:` label (any case) and
/// surrounding quotes or backticks (straight or curly, repeatedly) removed,
/// one final full stop removed (an ellipsis, `…` or `...`, is kept), at
/// most [`AGENT_MAX`] characters. `None` when nothing visible is left.
pub(crate) fn tidy_agent_title(raw: &str) -> Option<String> {
    let line = raw.lines().find(|l| has_visible(l))?;
    let line = clean(line);
    // Slices of `line` from here on: nothing is copied per label or quote
    // removed, so a title made of a million quotes costs no more than a
    // short one.
    let mut t = line.as_str();
    loop {
        let next = strip_quotes(strip_label(t));
        if next.len() == t.len() {
            break;
        }
        t = next;
    }
    if let Some(rest) = t.strip_suffix('.')
        && !t.ends_with("...")
    {
        t = strip_quotes(rest.trim_end());
    }
    let t = t.trim();
    has_visible(t).then(|| shorten(t, AGENT_MAX))
}

/// The beginning of `line` (at most [`LINE_MAX`] characters) as a title may
/// carry it: whitespace runs collapsed to one space and trimmed; control
/// characters (an escape sequence's among them) and the characters that
/// embed, override or isolate text direction removed. Marks that scripts
/// need (joiners, direction marks) stay.
fn clean(line: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in line.chars().take(LINE_MAX) {
        if c.is_whitespace() {
            gap = true;
        } else if !(c.is_control() || reorders_text(c)) {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        }
    }
    out
}

/// The bidirectional embedding, override and isolate controls: they change
/// the order text is shown in, which can make a title read as something
/// else than it is.
fn reorders_text(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Whether `s` has a character a person would see: not whitespace, not a
/// control character, and not one of the characters that are drawn as
/// nothing (zero-width and format characters, variation selectors, fillers,
/// tags).
fn has_visible(s: &str) -> bool {
    s.chars().any(|c| {
        !(c.is_whitespace()
            || c.is_control()
            || matches!(
                c,
                '\u{00AD}'
                    | '\u{034F}'
                    | '\u{061C}'
                    | '\u{115F}'
                    | '\u{1160}'
                    | '\u{17B4}'
                    | '\u{17B5}'
                    | '\u{180B}'..='\u{180F}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{206F}'
                    | '\u{3164}'
                    | '\u{FE00}'..='\u{FE0F}'
                    | '\u{FEFF}'
                    | '\u{FFA0}'
                    | '\u{1D173}'..='\u{1D17A}'
                    | '\u{E0000}'..='\u{E0FFF}'
            ))
    })
}

/// A leading `Title:` label removed, any case, and the space after it.
fn strip_label(s: &str) -> &str {
    const LABEL: &str = "title:";
    match s.get(..LABEL.len()) {
        Some(head) if head.eq_ignore_ascii_case(LABEL) => s[LABEL.len()..].trim_start(),
        _ => s,
    }
}

/// One pair of surrounding quotes or backticks removed, with the
/// whitespace inside them.
fn strip_quotes(s: &str) -> &str {
    const PAIRS: [(char, char); 7] = [
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
        ('“', '”'),
        ('‘', '’'),
        ('«', '»'),
        ('„', '“'),
    ];
    for (open, close) in PAIRS {
        if let Some(inner) = s
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
        {
            return inner.trim();
        }
    }
    // A lone backtick fence such as ```title``` is several pairs; the
    // caller repeats until nothing changes.
    s
}

/// `s` (already cleaned and trimmed) cut to at most `max` characters:
/// unchanged when it fits; otherwise cut at the last word boundary when
/// that keeps at least half of the room, else at a character, and ended
/// with `…` (which counts toward `max`). Never splits a `char`.
fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max || max == 0 {
        return s.to_owned();
    }
    let room = max - 1;
    // Byte index of the end of the first `room` characters, and whether a
    // word ends exactly there.
    let (end, next) = match s.char_indices().nth(room) {
        Some((i, c)) => (i, Some(c)),
        None => (s.len(), None),
    };
    let head = &s[..end];
    let cut = if next.is_some_and(char::is_whitespace) {
        head
    } else {
        match head.rfind(' ') {
            Some(i) if head[..i].chars().count() >= room / 2 => &head[..i],
            _ => head,
        }
    };
    let cut = cut.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':'));
    let mut out = cut.to_owned();
    out.push(ELLIPSIS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ac_protocol::model::{FileBlock, LineRange, SelectionBlock};

    fn text(t: &str) -> Vec<ContentBlock> {
        vec![ContentBlock::text(t)]
    }

    #[test]
    fn provisional_takes_the_first_line_with_text() {
        assert_eq!(
            provisional_title(&text("\n   \n  Fix   the\tlogin bug  \nand more")),
            Some("Fix the login bug".into())
        );
    }

    #[test]
    fn provisional_reads_only_text_blocks() {
        let input = vec![
            ContentBlock::File(FileBlock {
                path: "src/main.rs".into(),
                range: None,
            }),
            ContentBlock::Selection(SelectionBlock {
                path: "a.rs".into(),
                range: LineRange {
                    start_line: 1,
                    end_line: 2,
                },
                text: "selected code".into(),
            }),
            ContentBlock::text("  "),
            ContentBlock::text("Explain this"),
        ];
        assert_eq!(provisional_title(&input), Some("Explain this".into()));
    }

    #[test]
    fn provisional_is_none_without_text() {
        assert_eq!(provisional_title(&text(" \n\t\n")), None);
        assert_eq!(provisional_title(&[]), None);
    }

    #[test]
    fn provisional_fits_unchanged_at_the_limit() {
        let s = "a".repeat(PROVISIONAL_MAX);
        assert_eq!(provisional_title(&text(&s)), Some(s));
    }

    #[test]
    fn provisional_is_cut_at_a_word_with_an_ellipsis() {
        let p = "Refactor the session actor so that titles are derived from the first prompt";
        let t = provisional_title(&text(p)).unwrap();
        assert_eq!(
            t,
            "Refactor the session actor so that titles are derived from…"
        );
        assert!(t.chars().count() <= PROVISIONAL_MAX);
    }

    #[test]
    fn a_word_ending_exactly_at_the_cut_is_kept() {
        // 59 characters, then a space.
        let head = format!("{} {}", "a".repeat(29), "b".repeat(29));
        let t = shorten(&format!("{head} tail"), 60);
        assert_eq!(t, format!("{head}…"));
    }

    #[test]
    fn one_long_word_is_cut_at_a_character() {
        let t = shorten(&"x".repeat(100), 60);
        assert_eq!(t, format!("{}…", "x".repeat(59)));
        // A boundary too early is not reasonable.
        let t = shorten(&format!("ab {}", "y".repeat(100)), 60);
        assert_eq!(t.chars().count(), 60);
        assert!(t.starts_with("ab yyy"));
    }

    #[test]
    fn cutting_never_splits_a_character() {
        let s = "é".repeat(100);
        let t = shorten(&s, 60);
        assert_eq!(t.chars().count(), 60);
        assert!(t.ends_with('…'));
        let s = "日本語のテキスト ".repeat(20);
        let t = provisional_title(&text(&s)).unwrap();
        assert!(t.chars().count() <= 60);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn trailing_punctuation_before_the_ellipsis_goes() {
        let s = format!("{}, {}", "a".repeat(40), "b".repeat(40));
        assert_eq!(shorten(&s, 60), format!("{}…", "a".repeat(40)));
    }

    #[test]
    fn agent_title_is_tidied() {
        let t = |s: &str| tidy_agent_title(s);
        assert_eq!(t("Fix login bug"), Some("Fix login bug".into()));
        assert_eq!(
            t("\n\n  Fix   login\tbug.\nsecond"),
            Some("Fix login bug".into())
        );
        assert_eq!(t("Title: Fix login bug"), Some("Fix login bug".into()));
        assert_eq!(t("TITLE:Fix login bug"), Some("Fix login bug".into()));
        assert_eq!(t("\"Fix login bug\""), Some("Fix login bug".into()));
        assert_eq!(t("“Fix login bug.”"), Some("Fix login bug".into()));
        assert_eq!(t("'`Fix login bug`'"), Some("Fix login bug".into()));
        assert_eq!(t("Title: \"Fix login bug\"."), Some("Fix login bug".into()));
        assert_eq!(t("\"Title: Fix login bug\""), Some("Fix login bug".into()));
        assert_eq!(t("```Fix login bug```"), Some("Fix login bug".into()));
        assert_eq!(t("Fix login bug.."), Some("Fix login bug.".into()));
    }

    #[test]
    fn agent_title_keeps_an_ellipsis() {
        assert_eq!(
            tidy_agent_title("Wait for it..."),
            Some("Wait for it...".into())
        );
        assert_eq!(
            tidy_agent_title("Wait for it…"),
            Some("Wait for it…".into())
        );
    }

    #[test]
    fn agent_title_keeps_inner_quotes() {
        assert_eq!(
            tidy_agent_title("Rename \"foo\" to bar"),
            Some("Rename \"foo\" to bar".into())
        );
        assert_eq!(tidy_agent_title("Don't panic"), Some("Don't panic".into()));
    }

    #[test]
    fn an_empty_agent_title_is_none() {
        for s in ["", "  \n ", "\"\"", "Title:", "Title: \"\"", ".", "`.`"] {
            assert_eq!(tidy_agent_title(s), None, "{s:?}");
        }
    }

    #[test]
    fn a_long_agent_title_is_cut_to_eighty() {
        let s = "word ".repeat(40);
        let t = tidy_agent_title(&s).unwrap();
        assert!(t.chars().count() <= AGENT_MAX);
        assert!(t.ends_with("word…"));
    }

    #[test]
    fn a_title_carries_no_control_or_reordering_characters() {
        // A terminal's title and clear-screen sequences: the escape and
        // bell characters go, so nothing is left for a terminal to obey.
        assert_eq!(
            tidy_agent_title("\u{1b}]0;x\u{7}\u{1b}[2Jhi"),
            Some("]0;x[2Jhi".into())
        );
        // A right-to-left override that would show `gnp.exe` as `exe.png`.
        assert_eq!(tidy_agent_title("\u{202e}gnp.exe"), Some("gnp.exe".into()));
        assert_eq!(
            tidy_agent_title("a\u{2066}b\u{2069}c\u{0}d\u{9b}e"),
            Some("abcde".into())
        );
        // The same for a pasted prompt.
        assert_eq!(
            provisional_title(&text("Fix \u{1b}[31mthe\u{202e} bug")),
            Some("Fix [31mthe bug".into())
        );
        // Marks that scripts and emoji need are kept.
        assert_eq!(
            tidy_agent_title("می\u{200c}خواهم 👨\u{200d}👩"),
            Some("می\u{200c}خواهم 👨\u{200d}👩".into())
        );
    }

    #[test]
    fn a_title_of_only_invisible_characters_is_none() {
        for s in [
            "\u{200b}",
            "\u{200b}\u{feff} \u{2060}",
            "\u{202e}\u{202c}",
            "\u{1b}\u{7}",
        ] {
            assert_eq!(tidy_agent_title(s), None, "{s:?}");
            assert_eq!(provisional_title(&text(s)), None, "{s:?}");
        }
        // Nothing visible is left once the quotes or the label are gone.
        assert_eq!(tidy_agent_title("\"\u{200b}\""), None);
        assert_eq!(tidy_agent_title("Title: \u{00ad}"), None);
        // A line of invisible characters is passed over for the next one.
        assert_eq!(
            provisional_title(&text("\u{200b}\n\u{feff}\nReal text")),
            Some("Real text".into())
        );
        assert_eq!(
            tidy_agent_title("\u{200b}\nReal title"),
            Some("Real title".into())
        );
    }

    #[test]
    fn only_the_beginning_of_a_line_is_looked_at() {
        // A megabyte of quotes or labels costs what a short title costs
        // (this ran for seconds when every pass copied the string).
        let started = std::time::Instant::now();
        assert_eq!(tidy_agent_title(&"\"".repeat(4_000_000)), None);
        // What is left of such a line is whatever the cut left; it is short.
        let labels = tidy_agent_title(&"title:".repeat(1_000_000));
        assert!(labels.is_none_or(|t| t.chars().count() <= AGENT_MAX));
        let nested = format!("{}Deep{}", "\"".repeat(100), "\"".repeat(100));
        assert_eq!(tidy_agent_title(&nested), Some("Deep".into()));
        let long = "x".repeat(8_000_000);
        assert_eq!(
            provisional_title(&text(&long)).map(|t| t.chars().count()),
            Some(PROVISIONAL_MAX)
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
