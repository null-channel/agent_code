//! A conservative reader of bash command lines, for the `execute` rules.
//!
//! It splits a line into simple commands the way bash does: quoting
//! (`'…'`, `"…"`, `$'…'`, backslashes), line continuations, the operators
//! `;`, `&`, `&&`, `||`, `|`, `|&` and newlines, subshells `( … )`, brace
//! groups, `if`/`while`/`until` keywords, comments, redirections and
//! here-documents. Command substitutions (`$( … )`, backticks) and process
//! substitutions (`<( … )`, `>( … )`) are read too, so the commands inside
//! them can be checked against deny rules.
//!
//! It never runs or expands anything. A word whose value is only known when
//! bash runs (any `$` expansion, a substitution) is marked dynamic; a
//! redirection that writes a file marks its command; constructs it does not
//! understand (`case`, function definitions, arithmetic commands, …) mark the
//! whole line unsupported. The rule engine treats all of those as something
//! no pattern allow can cover.

mod word;

/// Deepest nesting of substitutions, subshells and `bash -c` strings read.
pub(crate) const MAX_DEPTH: usize = 16;

/// One word of a command, after quote removal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Word {
    /// The value; for a dynamic part, its source text.
    pub text: String,
    /// Some part of it was quoted or escaped.
    pub quoted: bool,
    /// It holds an expansion or a substitution.
    pub dynamic: bool,
    /// It holds an unquoted glob or brace pattern.
    pub glob: bool,
    /// Its first character is an unquoted glob or brace character, so it can
    /// expand to a name starting with `-`.
    pub glob_first: bool,
    /// It is `NAME=value` (or `NAME+=value`) with `NAME` unquoted.
    pub assign: bool,
    /// It assigns to an array element (`a[i]=v`), which bash evaluates as
    /// arithmetic.
    pub subscript: bool,
}

/// One simple command: its words, and why no pattern allow can cover it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Simple {
    pub id: usize,
    pub words: Vec<Word>,
    /// Set when the command has something a pattern allow cannot cover.
    pub opaque: Option<&'static str>,
    /// It has at least one redirection.
    pub redirected: bool,
}

impl Simple {
    fn is_empty(&self) -> bool {
        self.words.is_empty() && !self.redirected
    }

    fn mark(&mut self, why: &'static str) {
        self.opaque.get_or_insert(why);
    }
}

/// A parsed command line.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    /// The simple commands of the line, in order.
    pub commands: Vec<Simple>,
    /// Commands inside substitutions and here-documents.
    pub nested: Vec<Simple>,
    /// Why part of the line could not be read, if so.
    pub unsupported: Option<String>,
    next_id: usize,
}

/// Parses a command line.
pub(crate) fn parse(line: &str) -> Parsed {
    let mut out = Parsed::default();
    parse_into(line, 0, false, &mut out);
    out
}

/// Parses `text` (a `bash -c` string, a backtick body) into `out`, its
/// commands counting as nested when `nested`.
pub(crate) fn parse_into(text: &str, depth: usize, nested: bool, out: &mut Parsed) {
    if depth > MAX_DEPTH {
        fail(out, "commands nested too deeply");
        return;
    }
    let mut p = P {
        c: text.chars().collect(),
        i: 0,
        depth,
        out,
        heredocs: Vec::new(),
    };
    p.list(Term::End, nested);
}

fn fail(out: &mut Parsed, why: &str) {
    if out.unsupported.is_none() {
        out.unsupported = Some(why.to_owned());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Term {
    End,
    Paren,
}

struct Heredoc {
    delim: String,
    strip_tabs: bool,
    expand: bool,
    owner: usize,
}

/// Words that start or end a compound command; they are skipped and the
/// commands between them are read as usual.
const TRANSPARENT: &[&str] = &[
    "{", "}", "!", "if", "then", "else", "elif", "fi", "do", "done", "while", "until",
];

/// Files a redirection may write without making its command opaque.
const SINKS: &[&str] = &["/dev/null", "/dev/stdout", "/dev/stderr"];

struct P<'a> {
    c: Vec<char>,
    i: usize,
    depth: usize,
    out: &'a mut Parsed,
    heredocs: Vec<Heredoc>,
}

fn ends_word(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>'
    )
}

impl P<'_> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn at(&self, k: usize) -> Option<char> {
        self.c.get(self.i + k).copied()
    }

    fn fail(&mut self, why: &str) {
        fail(self.out, why);
    }

    fn new_simple(&mut self) -> Simple {
        self.out.next_id += 1;
        Simple {
            id: self.out.next_id,
            ..Simple::default()
        }
    }

    fn finish(&mut self, cur: &mut Simple, nested: bool) {
        let done = std::mem::replace(cur, self.new_simple());
        if done.is_empty() {
            return;
        }
        if nested {
            self.out.nested.push(done);
        } else {
            self.out.commands.push(done);
        }
    }

    fn skip_blanks(&mut self) {
        loop {
            match (self.peek(), self.at(1)) {
                (Some(' ' | '\t'), _) => self.i += 1,
                (Some('\\'), Some('\n')) => self.i += 2,
                _ => return,
            }
        }
    }

    /// Reads commands until the end, or until the `)` closing a
    /// substitution or subshell.
    fn list(&mut self, term: Term, nested: bool) {
        let mut cur = self.new_simple();
        loop {
            self.skip_blanks();
            let Some(ch) = self.peek() else {
                self.finish(&mut cur, nested);
                if term == Term::Paren {
                    self.fail("an unclosed `(`");
                }
                if !self.heredocs.is_empty() {
                    self.fail("a here-document without its body");
                }
                return;
            };
            match ch {
                '#' => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                '\n' => {
                    self.i += 1;
                    self.finish(&mut cur, nested);
                    self.read_heredocs();
                }
                ';' => {
                    if matches!(self.at(1), Some(';' | '&')) {
                        self.fail("a `case` statement");
                    }
                    self.i += 1;
                    self.finish(&mut cur, nested);
                }
                '&' if self.at(1) == Some('>') => self.redirect(&mut cur),
                '&' | '|' => {
                    self.i += 1;
                    if matches!(self.peek(), Some('&' | '|')) {
                        self.i += 1;
                    }
                    self.finish(&mut cur, nested);
                }
                '(' => {
                    if !cur.is_empty() {
                        // Keep reading what follows as commands, for denies.
                        self.fail("a function definition or a stray `(`");
                        self.i += 1;
                        self.finish(&mut cur, nested);
                    } else if self.at(1) == Some('(') {
                        self.fail("an arithmetic command `(( … ))`");
                        self.i += 2;
                    } else {
                        self.i += 1;
                        self.enter(nested);
                    }
                }
                ')' => {
                    self.i += 1;
                    if term == Term::Paren {
                        self.finish(&mut cur, nested);
                        return;
                    }
                    self.fail("an unmatched `)`");
                    self.finish(&mut cur, nested);
                }
                '<' | '>' if self.at(1) == Some('(') => {
                    let w = self.word();
                    cur.words.push(w);
                }
                '<' | '>' => self.redirect(&mut cur),
                _ => {
                    let before = self.i;
                    let w = self.word();
                    if self.i == before {
                        self.fail("a character it cannot read");
                        self.i += 1;
                        continue;
                    }
                    if matches!(self.peek(), Some('<' | '>')) && self.at(1) != Some('(') {
                        if !w.quoted
                            && !w.text.is_empty()
                            && w.text.bytes().all(|b| b.is_ascii_digit())
                        {
                            self.redirect(&mut cur);
                            continue;
                        }
                        if !w.quoted && w.text.starts_with('{') && w.text.ends_with('}') {
                            self.fail("a named file descriptor `{name}>`");
                        }
                    }
                    if cur.is_empty() && !w.quoted && !w.dynamic {
                        let t = w.text.as_str();
                        if TRANSPARENT.contains(&t) {
                            continue;
                        }
                        match t {
                            "for" | "select" => {
                                self.loop_header(nested);
                                continue;
                            }
                            "case" | "function" | "coproc" => {
                                self.fail("a `case`, `function` or `coproc` construct");
                            }
                            _ => {}
                        }
                    }
                    cur.words.push(w);
                }
            }
        }
    }

    /// A subshell or substitution body, one level deeper.
    fn enter(&mut self, nested: bool) {
        if self.depth >= MAX_DEPTH {
            self.fail("commands nested too deeply");
            self.i = self.c.len();
            return;
        }
        self.depth += 1;
        self.list(Term::Paren, nested);
        self.depth -= 1;
    }

    /// `for NAME in WORDS` or `select …`: the words are read (so their
    /// substitutions are seen) but are not a command.
    fn loop_header(&mut self, nested: bool) {
        let mut dynamic = false;
        loop {
            self.skip_blanks();
            match self.peek() {
                None | Some(';' | '\n' | '&' | '|' | ')') => break,
                Some('(') => {
                    self.fail("a C-style `for (( … ))` loop");
                    break;
                }
                Some('<' | '>') if self.at(1) != Some('(') => break,
                Some(_) => dynamic |= self.word().dynamic,
            }
        }
        if dynamic {
            let mut s = self.new_simple();
            s.words.push(Word {
                text: "for".to_owned(),
                ..Word::default()
            });
            s.mark("a loop over expanded words");
            if nested {
                self.out.nested.push(s);
            } else {
                self.out.commands.push(s);
            }
        }
    }

    /// A redirection at the cursor (after any file descriptor number).
    fn redirect(&mut self, cur: &mut Simple) {
        cur.redirected = true;
        let ops = [
            "&>>", "&>", "<<<", "<<-", "<<", "<>", "<&", "<", ">>", ">|", ">&", ">",
        ];
        let Some(op) = ops
            .iter()
            .find(|op| op.chars().enumerate().all(|(k, c)| self.at(k) == Some(c)))
        else {
            self.i += 1;
            return;
        };
        self.i += op.len();
        self.skip_blanks();
        if self
            .peek()
            .is_none_or(|c| ends_word(c) && !(matches!(c, '<' | '>') && self.at(1) == Some('(')))
        {
            self.fail("a redirection without a target");
            return;
        }
        let target = self.word();
        // bash itself opens `/dev/tcp/HOST/PORT`: a network connection.
        if *op != "<<<" && *op != "<<" && *op != "<<-" {
            let t = target.text.as_str();
            if t.starts_with("/dev/tcp/") || t.starts_with("/dev/udp/") {
                cur.mark("a redirection that opens a network connection");
            }
        }
        match *op {
            "<<" | "<<-" => self.heredocs.push(Heredoc {
                delim: target.text.clone(),
                strip_tabs: *op == "<<-",
                expand: !target.quoted,
                owner: cur.id,
            }),
            "<<<" | "<" => {
                if target.dynamic {
                    cur.mark("an input redirection with an expansion");
                }
            }
            "<&" | ">&"
                if !target.dynamic
                    && (target.text == "-" || target.text.bytes().all(|b| b.is_ascii_digit()))
                    && !target.text.is_empty() => {}
            "<&" => cur.mark("an input redirection from a file"),
            _ => {
                if target.dynamic || !SINKS.contains(&target.text.as_str()) {
                    cur.mark("a redirection that writes a file");
                }
            }
        }
    }

    /// Reads the bodies of the here-documents opened on the line just
    /// ended.
    fn read_heredocs(&mut self) {
        for doc in std::mem::take(&mut self.heredocs) {
            let mut body = String::new();
            let mut closed = false;
            while self.peek().is_some() {
                let mut line = String::new();
                while let Some(c) = self.peek() {
                    self.i += 1;
                    if c == '\n' {
                        break;
                    }
                    line.push(c);
                }
                let cmp = if doc.strip_tabs {
                    line.trim_start_matches('\t')
                } else {
                    line.as_str()
                };
                if cmp == doc.delim {
                    closed = true;
                    break;
                }
                body.push_str(&line);
                body.push('\n');
            }
            if !closed {
                self.fail("an unterminated here-document");
            }
            if doc.expand && (body.contains('$') || body.contains('`')) {
                let mut w = Word::default();
                {
                    let mut sub = P {
                        c: body.chars().collect(),
                        i: 0,
                        depth: self.depth + 1,
                        out: &mut *self.out,
                        heredocs: Vec::new(),
                    };
                    sub.dquote(&mut w, None);
                }
                if w.dynamic {
                    self.mark_owner(doc.owner, "a here-document with an expansion");
                }
            }
        }
    }

    fn mark_owner(&mut self, id: usize, why: &'static str) {
        if let Some(s) = self
            .out
            .commands
            .iter_mut()
            .chain(self.out.nested.iter_mut())
            .find(|s| s.id == id)
        {
            s.mark(why);
        }
    }
}

/// A shell variable name.
pub(crate) fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
