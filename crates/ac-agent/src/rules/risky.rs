//! Arguments that turn a reading command into one that writes files or
//! runs other commands, so that a pattern allow such as `git diff*`, `sed*`
//! or `printf*` does not cover them: output-file options, `-exec`-style
//! options, `sed` scripts with `e`, `w` or `W` commands (or `s///e`,
//! `s///w`), `awk` programs that can run commands or write files
//! (`system`, `|`, `>`, `getline`), and bash builtins given a variable name
//! with an array subscript (`printf -v 'a[$(cmd)]'`, `test -v`, `read`),
//! which bash evaluates as arithmetic and so runs the substitution inside.

use super::command::base;

/// Long options that write files or run commands, for any command.
const ANY_LONG: &[&str] = &["output", "output-file", "log-file"];

/// Per command: long options (matched with GNU-style abbreviations) and
/// short options (matched exactly or as the start of a cluster).
const RISKY: &[(&str, &[&str], &[&str])] = &[
    (
        "git",
        &[
            "output",
            "output-directory",
            "no-index",
            "ext-diff",
            "exec",
            "upload-pack",
            "receive-pack",
            "open-files-in-pager",
            "template",
            "config",
            "config-env",
            "exec-path",
            "git-dir",
            "work-tree",
            "extcmd",
            "tool",
        ],
        &["-O", "-x"],
    ),
    ("sort", &["output", "compress-program"], &["-o"]),
    (
        "curl",
        &[
            "output",
            "remote-name",
            "remote-name-all",
            "config",
            "dump-header",
            "cookie-jar",
            "trace",
            "trace-ascii",
            "stderr",
            "libcurl",
            "upload-file",
            "output-dir",
        ],
        &["-o", "-O", "-K", "-D", "-c", "-T"],
    ),
    (
        "wget",
        &[
            "output-document",
            "output-file",
            "append-output",
            "directory-prefix",
            "execute",
            "input-file",
            "config",
        ],
        &["-O", "-o", "-a", "-P", "-e", "-i"],
    ),
    (
        "find",
        &[],
        &[
            "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf",
            "-fls",
        ],
    ),
    ("fd", &["exec", "exec-batch"], &["-x", "-X"]),
    ("rg", &["pre", "pre-glob"], &[]),
    ("sed", &["in-place", "file"], &["-i", "-f"]),
    (
        "tar",
        &[
            "to-command",
            "use-compress-program",
            "checkpoint-action",
            "info-script",
            "new-volume-script",
        ],
        &["-I", "-F"],
    ),
    ("less", &["log-file"], &["-o", "-O"]),
];

/// An argument of `argv` that makes it write files or run commands, if
/// any. `tee` with a file and `cp`/`mv`-style writers are not in the
/// table: a prefix allow for them already says "write files".
pub(crate) fn risky_option(argv: &[String]) -> Option<String> {
    let name = argv.first().map(|w| base(w).to_lowercase())?;
    let entry = RISKY.iter().find(|(n, _, _)| *n == name);
    let (long, short): (&[&str], &[&str]) = match entry {
        Some((_, l, s)) => (l, s),
        None => (&[], &[]),
    };
    if name == "tee" {
        return argv[1..]
            .iter()
            .find(|a| !a.starts_with('-') || a.as_str() == "-")
            .cloned();
    }
    if name == "git"
        && let Some(g) = git_global(&argv[1..])
    {
        return Some(g);
    }
    if let Some(why) = risky_program(&name, &argv[1..]) {
        return Some(why.to_owned());
    }
    for a in &argv[1..] {
        if a == "--" {
            break;
        }
        if let Some(opt) = a.strip_prefix("--") {
            let opt = opt.split_once('=').map_or(opt, |(o, _)| o);
            if opt.len() >= 2 && long.iter().any(|l| l.starts_with(opt)) {
                return Some(format!("--{opt}"));
            }
            if ANY_LONG.contains(&opt) {
                return Some(format!("--{opt}"));
            }
            continue;
        }
        if a.starts_with('-') && a.len() > 1 {
            for s in short {
                if a == s || (s.len() == 2 && a.starts_with(s)) {
                    return Some((*s).to_owned());
                }
            }
            // A cluster of short options (`sort -ro FILE`, `curl -sSo
            // FILE`): any risky letter in it counts.
            for s in short.iter().filter(|s| s.len() == 2) {
                if a.chars().skip(1).any(|c| s.ends_with(c)) {
                    return Some((*s).to_owned());
                }
            }
        }
    }
    None
}

/// `git -c name=value` before the subcommand (which can set a pager, an
/// editor, an alias or a hook path to any command).
fn git_global(args: &[String]) -> Option<String> {
    let mut k = 0;
    while let Some(a) = args.get(k) {
        if !a.starts_with('-') {
            return None;
        }
        if a == "-c" || (a.starts_with("-c") && !a.starts_with("--")) {
            return Some("-c".to_owned());
        }
        k += if matches!(a.as_str(), "-C" | "--namespace") {
            2
        } else {
            1
        };
    }
    None
}

/// Bash builtins that take a variable name, which with an array subscript
/// (`a[$(cmd)]`) bash evaluates as arithmetic, running the substitution.
const NAME_BUILTINS: &[&str] = &[
    "printf",
    "read",
    "test",
    "[",
    "[[",
    "let",
    "mapfile",
    "readarray",
    "declare",
    "typeset",
    "local",
    "export",
    "readonly",
    "unset",
    "getopts",
    "wait",
];

/// Commands whose argument is a program: `sed` scripts, `awk` programs
/// and the name-taking builtins.
fn risky_program(name: &str, args: &[String]) -> Option<&'static str> {
    if NAME_BUILTINS.contains(&name) {
        let subscript = |a: &String| a.contains('[') && (a.contains('$') || a.contains('`'));
        return args
            .iter()
            .any(subscript)
            .then_some("a variable name with a subscript");
    }
    match name {
        "sed" | "gsed" => sed_args(args),
        "awk" | "gawk" | "mawk" | "nawk" => awk_args(args),
        _ => None,
    }
}

/// `sed`: in-place editing, script files, and scripts that run commands or
/// write files.
fn sed_args(args: &[String]) -> Option<&'static str> {
    const WHY: &str = "a sed script or option that writes files or runs commands";
    let mut scripts: Vec<&str> = Vec::new();
    let mut operands: Vec<&str> = Vec::new();
    let mut k = 0;
    while let Some(a) = args.get(k) {
        k += 1;
        if a == "--" {
            operands.extend(args[k..].iter().map(String::as_str));
            break;
        }
        if let Some(long) = a.strip_prefix("--") {
            let (opt, value) = match long.split_once('=') {
                Some((o, v)) => (o, Some(v)),
                None => (long, None),
            };
            match opt {
                o if o.len() >= 2 && "in-place".starts_with(o) => return Some(WHY),
                o if o.len() >= 2 && "file".starts_with(o) => return Some(WHY),
                o if o.len() >= 2 && "expression".starts_with(o) => match value {
                    Some(v) => scripts.push(v),
                    None => {
                        scripts.push(args.get(k).map_or("", String::as_str));
                        k += 1;
                    }
                },
                o if o.len() >= 2 && "line-length".starts_with(o) && value.is_none() => k += 1,
                _ => {}
            }
            continue;
        }
        if a.starts_with('-') && a.len() > 1 {
            for (n, c) in a.char_indices().skip(1) {
                match c {
                    'i' | 'f' => return Some(WHY),
                    'e' | 'l' => {
                        let rest = &a[n + 1..];
                        let value = if rest.is_empty() {
                            k += 1;
                            args.get(k - 1).map_or("", String::as_str)
                        } else {
                            rest
                        };
                        if c == 'e' {
                            scripts.push(value);
                        }
                        break;
                    }
                    _ => {}
                }
            }
            continue;
        }
        operands.push(a);
    }
    if scripts.is_empty()
        && let Some(first) = operands.first()
    {
        scripts.push(first);
    }
    scripts.iter().any(|s| sed_script_risky(s)).then_some(WHY)
}

/// Whether a sed script has a command that runs commands or writes files
/// (`e`, `w`, `W`, or the `e` and `w` flags of `s`). Anything it cannot
/// read counts as risky.
fn sed_script_risky(script: &str) -> bool {
    let c: Vec<char> = script.chars().collect();
    let mut i = 0;
    // Skips a `/regex/` or `\cregexc` address or an `s`/`y` part ending at
    // `delim`; false when it does not close.
    let skip_to = |i: &mut usize, delim: char| -> bool {
        while *i < c.len() {
            match c[*i] {
                '\\' => *i += 2,
                ch if ch == delim => {
                    *i += 1;
                    return true;
                }
                '\n' => return false,
                _ => *i += 1,
            }
        }
        false
    };
    while i < c.len() {
        // Separators, blanks and block braces.
        if matches!(c[i], ' ' | '\t' | '\n' | ';' | '{' | '}' | '!') {
            i += 1;
            continue;
        }
        if c[i] == '#' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            continue;
        }
        // Addresses.
        match c[i] {
            '0'..='9' | '$' | ',' | '~' | '+' => {
                i += 1;
                continue;
            }
            '/' => {
                i += 1;
                if !skip_to(&mut i, '/') {
                    return true;
                }
                while i < c.len() && matches!(c[i], 'I' | 'M') {
                    i += 1;
                }
                continue;
            }
            '\\' => {
                let Some(&d) = c.get(i + 1) else { return true };
                i += 2;
                if !skip_to(&mut i, d) {
                    return true;
                }
                continue;
            }
            _ => {}
        }
        let cmd = c[i];
        i += 1;
        match cmd {
            'e' | 'w' | 'W' => return true,
            's' | 'y' => {
                let Some(&d) = c.get(i) else { return true };
                if d == '\n' || d == '\\' {
                    return true;
                }
                i += 1;
                if !skip_to(&mut i, d) || !skip_to(&mut i, d) {
                    return true;
                }
                if cmd == 's' {
                    while i < c.len() && !matches!(c[i], ';' | '\n' | '}' | ' ' | '\t' | '#') {
                        if matches!(c[i], 'e' | 'w' | 'W') {
                            return true;
                        }
                        i += 1;
                    }
                }
            }
            // Text or a file name to the end of the line.
            'a' | 'i' | 'c' | 'r' | 'R' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            // A label to the end of the command.
            'b' | 't' | 'T' | ':' => {
                while i < c.len() && !matches!(c[i], '\n' | ';' | '}') {
                    i += 1;
                }
            }
            'q' | 'Q' | 'l' | 'L' => {
                while i < c.len() && (c[i].is_ascii_digit() || c[i] == ' ') {
                    i += 1;
                }
            }
            'p' | 'P' | 'd' | 'D' | 'n' | 'N' | 'g' | 'G' | 'h' | 'H' | 'x' | '=' | 'z' | 'F' => {}
            _ => return true,
        }
    }
    false
}

/// `awk`: options that load or write files, and programs that can run
/// commands or write files.
fn awk_args(args: &[String]) -> Option<&'static str> {
    const WHY: &str = "an awk program or option that writes files or runs commands";
    let mut program: Option<&str> = None;
    let mut k = 0;
    while let Some(a) = args.get(k) {
        k += 1;
        if a == "--" {
            if program.is_none() {
                program = args.get(k).map(String::as_str);
            }
            break;
        }
        if !a.starts_with('-') || a == "-" {
            if program.is_none() {
                program = Some(a);
            }
            // The rest are files and `var=value` operands.
            break;
        }
        match a.as_str() {
            "-v" | "-F" | "--assign" | "--field-separator" => k += 1,
            "-e" | "--source" => {
                program = args.get(k).map(String::as_str);
                k += 1;
            }
            s if s.starts_with("-v") || s.starts_with("-F") => {}
            s if s.starts_with("--assign=") || s.starts_with("--field-separator=") => {}
            s if s.starts_with("--source=") => program = s.strip_prefix("--source="),
            "-b"
            | "-c"
            | "-P"
            | "-r"
            | "-S"
            | "-n"
            | "-N"
            | "-M"
            | "-t"
            | "--sandbox"
            | "--posix"
            | "--traditional"
            | "--characters-as-bytes"
            | "--re-interval"
            | "--non-decimal-data"
            | "--use-lc-numeric"
            | "--bignum"
            | "--lint-old" => {}
            _ => return Some(WHY),
        }
    }
    let p = program?;
    ["system", "|", ">", "getline", "@"]
        .iter()
        .any(|t| p.contains(t))
        .then_some(WHY)
}
