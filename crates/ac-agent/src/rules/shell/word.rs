//! Reading one word: quotes, escapes, expansions and substitutions.

use super::{P, Word, ends_word, is_name, parse_into};

impl P<'_> {
    /// One word, up to an unquoted metacharacter.
    pub(super) fn word(&mut self) -> Word {
        let mut w = Word::default();
        // Unquoted name characters so far (for assignments).
        let mut plain = true;
        let start = self.i;
        while let Some(ch) = self.peek() {
            let first = self.i == start;
            if first && matches!(ch, '<' | '>') && self.at(1) == Some('(') {
                self.i += 2;
                self.enter(true);
                self.push_raw(&mut w, start);
                w.dynamic = true;
                plain = false;
                continue;
            }
            if ends_word(ch) {
                break;
            }
            match ch {
                '\\' => {
                    plain = false;
                    match self.at(1) {
                        Some('\n') => self.i += 2,
                        Some(n) => {
                            w.text.push(n);
                            w.quoted = true;
                            self.i += 2;
                        }
                        None => {
                            w.text.push('\\');
                            self.i += 1;
                        }
                    }
                }
                '\'' => {
                    plain = false;
                    w.quoted = true;
                    self.i += 1;
                    loop {
                        match self.peek() {
                            None => {
                                self.fail("an unclosed quote");
                                break;
                            }
                            Some('\'') => {
                                self.i += 1;
                                break;
                            }
                            Some(c) => {
                                w.text.push(c);
                                self.i += 1;
                            }
                        }
                    }
                }
                '"' => {
                    plain = false;
                    w.quoted = true;
                    self.i += 1;
                    self.dquote(&mut w, Some('"'));
                }
                '$' => {
                    plain = false;
                    self.dollar(&mut w, false);
                }
                '`' => {
                    plain = false;
                    self.backtick(&mut w);
                }
                '=' if plain && !w.assign && is_name(w.text.trim_end_matches('+')) => {
                    w.assign = true;
                    w.text.push('=');
                    self.i += 1;
                }
                '*' | '?' | '[' | '{' => {
                    if ch == '[' && plain && is_name(&w.text) && self.subscript_follows() {
                        w.subscript = true;
                        w.assign = true;
                    }
                    let is_glob = match ch {
                        '[' => self.closes_in_word(']'),
                        '{' => self.brace_pattern(),
                        _ => true,
                    };
                    if is_glob && !w.subscript {
                        if w.text.is_empty() {
                            w.glob_first = true;
                        }
                        w.glob = true;
                    }
                    plain = false;
                    w.text.push(ch);
                    self.i += 1;
                }
                _ => {
                    if !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '+') {
                        plain = false;
                    }
                    w.text.push(ch);
                    self.i += 1;
                }
            }
        }
        w
    }

    pub(super) fn push_raw(&self, w: &mut Word, from: usize) {
        w.text.extend(&self.c[from..self.i.min(self.c.len())]);
    }

    /// True when an unquoted `close` follows in the same word.
    pub(super) fn closes_in_word(&self, close: char) -> bool {
        self.c[self.i + 1..]
            .iter()
            .take_while(|c| !ends_word(**c) && !matches!(c, '\'' | '"' | '\\' | '$' | '`'))
            .any(|c| *c == close)
    }

    /// `{a,b}` or `{1..3}` in the same word.
    pub(super) fn brace_pattern(&self) -> bool {
        let rest: String = self.c[self.i + 1..]
            .iter()
            .take_while(|c| !ends_word(**c))
            .collect();
        match rest.find('}') {
            Some(end) => rest[..end].contains(',') || rest[..end].contains(".."),
            None => false,
        }
    }

    /// `[…]=` or `[…]+=` follows: an array element assignment.
    pub(super) fn subscript_follows(&self) -> bool {
        let rest: String = self.c[self.i..]
            .iter()
            .take_while(|c| !matches!(c, ' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>'))
            .collect();
        rest.find(']')
            .is_some_and(|e| rest[e + 1..].starts_with('=') || rest[e + 1..].starts_with("+="))
    }

    /// The inside of a double-quoted string (or an expanding here-document
    /// body when `stop` is `None`).
    pub(super) fn dquote(&mut self, w: &mut Word, stop: Option<char>) {
        loop {
            let Some(ch) = self.peek() else {
                if stop.is_some() {
                    self.fail("an unclosed quote");
                }
                return;
            };
            if Some(ch) == stop {
                self.i += 1;
                return;
            }
            match ch {
                '\\' => match self.at(1) {
                    Some('\n') => self.i += 2,
                    Some(n @ ('$' | '`' | '"' | '\\')) => {
                        w.text.push(n);
                        self.i += 2;
                    }
                    _ => {
                        w.text.push('\\');
                        self.i += 1;
                    }
                },
                '$' => self.dollar(w, true),
                '`' => self.backtick(w),
                _ => {
                    w.text.push(ch);
                    self.i += 1;
                }
            }
        }
    }

    /// `$…` at the cursor.
    pub(super) fn dollar(&mut self, w: &mut Word, in_dquote: bool) {
        let start = self.i;
        match self.at(1) {
            Some('(') if self.at(2) == Some('(') => {
                self.i += 3;
                self.balanced('(', ')');
                // The arithmetic ends with `))`; `balanced` ate one `)`.
                if self.peek() == Some(')') {
                    self.i += 1;
                } else {
                    self.fail("an unclosed `$((`");
                }
            }
            Some('(') => {
                self.i += 2;
                self.enter(true);
            }
            Some('{') => {
                self.i += 2;
                self.balanced('{', '}');
            }
            Some('[') => {
                self.i += 2;
                self.balanced('[', ']');
            }
            Some('\'') if !in_dquote => {
                self.i += 2;
                self.ansi_c(w);
                return;
            }
            Some('"') if !in_dquote => {
                // `$"…"`: a translated string, read as a double-quoted one.
                self.i += 2;
                w.quoted = true;
                self.dquote(w, Some('"'));
                return;
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                self.i += 1;
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    self.i += 1;
                }
            }
            Some(c) if c.is_ascii_digit() || "@*#?-$!".contains(c) => self.i += 2,
            _ => {
                w.text.push('$');
                self.i += 1;
                return;
            }
        }
        w.dynamic = true;
        self.push_raw(w, start);
    }

    /// Skips past the `close` matching an `open` already read, reading any
    /// substitution inside.
    pub(super) fn balanced(&mut self, open: char, close: char) {
        let mut level = 0usize;
        let mut scratch = Word::default();
        loop {
            let Some(ch) = self.peek() else {
                self.fail("an unclosed expansion");
                return;
            };
            match ch {
                c if c == close => {
                    self.i += 1;
                    if level == 0 {
                        return;
                    }
                    level -= 1;
                }
                c if c == open => {
                    level += 1;
                    self.i += 1;
                }
                '\\' => self.i += 2,
                '\'' => {
                    self.i += 1;
                    while self.peek().is_some_and(|c| c != '\'') {
                        self.i += 1;
                    }
                    self.i += 1;
                }
                '"' => {
                    self.i += 1;
                    self.dquote(&mut scratch, Some('"'));
                }
                '$' => self.dollar(&mut scratch, false),
                '`' => self.backtick(&mut scratch),
                _ => self.i += 1,
            }
        }
    }

    /// `$'…'` after the opening quote.
    pub(super) fn ansi_c(&mut self, w: &mut Word) {
        w.quoted = true;
        loop {
            match self.peek() {
                None => {
                    self.fail("an unclosed quote");
                    return;
                }
                Some('\'') => {
                    self.i += 1;
                    return;
                }
                Some('\\') => {
                    let n = self.at(1);
                    self.i += 2;
                    let decoded = match n {
                        Some('n') => '\n',
                        Some('t') => '\t',
                        Some('r') => '\r',
                        Some('e' | 'E') => '\u{1b}',
                        Some('a') => '\u{7}',
                        Some('b') => '\u{8}',
                        Some('f') => '\u{c}',
                        Some('v') => '\u{b}',
                        Some(c @ ('\\' | '\'' | '"' | '?')) => c,
                        Some(_) => {
                            // Numeric and control escapes: the value cannot
                            // be told without decoding them; keep the line
                            // out of pattern allows.
                            w.dynamic = true;
                            '\\'
                        }
                        None => '\\',
                    };
                    w.text.push(decoded);
                }
                Some(c) => {
                    w.text.push(c);
                    self.i += 1;
                }
            }
        }
    }

    /// `` `…` ``: the body is unescaped and read as nested commands.
    pub(super) fn backtick(&mut self, w: &mut Word) {
        let start = self.i;
        self.i += 1;
        let mut body = String::new();
        loop {
            match self.peek() {
                None => {
                    self.fail("an unclosed backtick");
                    break;
                }
                Some('`') => {
                    self.i += 1;
                    break;
                }
                Some('\\') => {
                    match self.at(1) {
                        Some(n @ ('$' | '`' | '\\')) => body.push(n),
                        Some(n) => {
                            body.push('\\');
                            body.push(n);
                        }
                        None => body.push('\\'),
                    }
                    self.i += 2;
                }
                Some(c) => {
                    body.push(c);
                    self.i += 1;
                }
            }
        }
        parse_into(&body, self.depth + 1, true, self.out);
        w.dynamic = true;
        self.push_raw(w, start);
    }
}
