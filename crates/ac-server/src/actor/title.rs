//! The rules for automatic session titles (sessions-and-projects.md
//! section 2), as pure functions: the provisional title taken from a
//! prompt, and the tidying of a title an agent sends.

use ac_protocol::model::ContentBlock;

/// The longest provisional title, in characters (`…` included).
pub(crate) const PROVISIONAL_MAX: usize = 60;
/// The longest title taken from an agent, in characters (`…` included).
pub(crate) const AGENT_MAX: usize = 80;

/// The mark a shortened title ends with.
const ELLIPSIS: char = '…';

/// The provisional title for a prompt: the first line of the person's
/// typed text (text blocks only; files, selections, images and diagnostics
/// are context, not what they typed) that has non-whitespace characters,
/// with whitespace runs collapsed to one space, at most
/// [`PROVISIONAL_MAX`] characters. `None` when the prompt has no text.
pub(crate) fn provisional_title(input: &[ContentBlock]) -> Option<String> {
    let line = input
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text(t) => Some(t.text.as_str()),
            _ => None,
        })
        .flat_map(str::lines)
        .find(|l| !l.trim().is_empty())?;
    Some(shorten(&collapse(line), PROVISIONAL_MAX))
}

/// Tidies a title an agent sent: its first non-empty line, a leading
/// `Title:` label (any case) and surrounding quotes or backticks (straight
/// or curly, repeatedly) removed, whitespace collapsed, one final full stop
/// removed (an ellipsis, `…` or `...`, is kept), at most [`AGENT_MAX`]
/// characters. `None` when nothing is left.
pub(crate) fn tidy_agent_title(raw: &str) -> Option<String> {
    let line = raw.lines().find(|l| !l.trim().is_empty())?;
    let mut t = collapse(line);
    loop {
        let before = t.len();
        t = strip_label(&t).to_owned();
        t = strip_quotes(&t).to_owned();
        if t.len() == before {
            break;
        }
    }
    if t.ends_with('.') && !t.ends_with("...") {
        t.pop();
        t = strip_quotes(t.trim_end()).to_owned();
    }
    let t = t.trim();
    if t.is_empty() {
        return None;
    }
    Some(shorten(t, AGENT_MAX))
}

/// Whitespace runs collapsed to one space; trimmed.
fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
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

/// `s` (already collapsed and trimmed) cut to at most `max` characters:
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
}
