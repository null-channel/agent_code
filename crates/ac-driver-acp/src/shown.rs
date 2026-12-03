//! Text from the agent's settings or from the agent itself that ends up in
//! a message shown to the person: always bounded, and labelled as what the
//! agent printed.

/// The most characters of a command line put in a message.
const COMMAND_CHARS: usize = 200;

/// The most characters of the agent's stderr put in a message (its tail).
const STDERR_CHARS: usize = 600;

/// The first `max` characters of `s`, with `…` when cut.
fn head(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", &s[..cut]),
        None => s.to_owned(),
    }
}

/// The last `max` characters of `s`, with `…` when cut.
fn tail(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        return s.to_owned();
    }
    let skip = count - max;
    match s.char_indices().nth(skip) {
        Some((cut, _)) => format!("…{}", &s[cut..]),
        None => String::new(),
    }
}

/// A program name or command line, bounded.
pub(crate) fn command(s: &str) -> String {
    head(s, COMMAND_CHARS)
}

/// A suffix for a message carrying the tail of the agent's stderr, bounded
/// and labelled; empty when there is none.
pub(crate) fn stderr_suffix(stderr: &str) -> String {
    let stderr = stderr.trim();
    if stderr.is_empty() {
        return String::new();
    }
    format!(
        "; the agent's stderr ended with (as printed by the agent): {}",
        tail(stderr, STDERR_CHARS)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_cut_on_character_boundaries() {
        assert_eq!(head("abc", 5), "abc");
        assert_eq!(head("héllo", 2), "hé…");
        assert_eq!(tail("héllo", 3), "…llo");
        assert_eq!(tail("ab", 3), "ab");
        let long = "é".repeat(5000);
        assert_eq!(command(&long).chars().count(), COMMAND_CHARS + 1);
    }

    #[test]
    fn stderr_is_labelled_and_bounded() {
        assert_eq!(stderr_suffix("  \n"), "");
        let s = stderr_suffix(&"x".repeat(10_000));
        assert!(s.starts_with("; the agent's stderr ended with (as printed by the agent): …"));
        assert!(s.len() < STDERR_CHARS + 100);
    }
}
