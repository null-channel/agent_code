//! What a simple command really runs, for the `execute` rules.
//!
//! A deny rule is checked against every form of a command a person would
//! recognise: as written (after quote removal), without leading variable
//! assignments, with the command word's directory dropped (`/bin/rm` is
//! `rm`) or lower-cased, and with known wrappers (`command`, `env`, `sudo`,
//! `xargs`, `nice`, …) peeled off. Strings run by `bash -c`, `eval`,
//! `env -S` and `watch`, and the commands of `find -exec` and `fd -x`, are
//! read as commands too.
//!
//! [`risky_option`] names arguments that turn a reading command into one
//! that writes files or runs other commands; a pattern allow such as
//! `git diff*` does not cover them.

use super::shell::{Simple, is_name};

/// Deepest wrapper nesting followed.
const MAX_WRAPPERS: usize = 8;

/// What the rules check about one simple command.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    /// Every form deny and ask rules are checked against.
    pub forms: Vec<String>,
    /// The argument lists at each wrapper level, for [`risky_option`].
    pub argvs: Vec<Vec<String>>,
    /// Shell text the command runs (`bash -c`, `eval`, …), to read as
    /// commands.
    pub scripts: Vec<String>,
}

/// The words of a command as one line: the form pattern allows match.
pub(crate) fn allow_form(cmd: &Simple) -> String {
    cmd.words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why no pattern allow covers the command, if anything does stop it:
/// its own marks from the parser, a dynamic word, an assignment that only
/// sets variables or assigns to an array element, or a glob that could
/// expand to an option.
pub(crate) fn opaque(cmd: &Simple) -> Option<&'static str> {
    if let Some(why) = cmd.opaque {
        return Some(why);
    }
    if cmd.words.iter().any(|w| w.dynamic) {
        return Some("an expansion or substitution");
    }
    if cmd.words.iter().any(|w| w.subscript) {
        return Some("an array element assignment");
    }
    let lead = cmd.words.iter().take_while(|w| w.assign).count();
    if lead > 0 && lead == cmd.words.len() {
        return Some("a variable assignment");
    }
    let mut options_ended = false;
    for (k, w) in cmd.words.iter().enumerate().skip(lead) {
        if w.glob && (k == lead || (w.glob_first && !options_ended)) {
            return Some("a file name pattern that could expand to an option");
        }
        if w.text == "--" && !w.glob {
            options_ended = true;
        }
    }
    None
}

/// The forms, argument lists and scripts of a command.
pub(crate) fn facts(cmd: &Simple) -> Facts {
    let words: Vec<String> = cmd.words.iter().map(|w| w.text.clone()).collect();
    let mut f = Facts::default();
    f.forms.push(words.join(" "));
    unwrap(&words, &mut f, 0);
    f.forms.dedup();
    f
}

fn base(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn add_forms(argv: &[String], f: &mut Facts) {
    let joined = argv.join(" ");
    let mut forms = vec![joined];
    if let Some((first, rest)) = argv.split_first() {
        let b = base(first);
        let tail = |name: &str| {
            let mut v = vec![name.to_owned()];
            v.extend(rest.iter().cloned());
            v.join(" ")
        };
        forms.push(tail(b));
        forms.push(tail(&b.to_lowercase()));
    }
    for form in forms {
        if !f.forms.contains(&form) {
            f.forms.push(form);
        }
    }
}

/// Peels assignments and wrappers off `argv`, recording each level.
fn unwrap(argv: &[String], f: &mut Facts, depth: usize) {
    if depth > MAX_WRAPPERS {
        return;
    }
    let lead = argv.iter().take_while(|w| is_assignment(w)).count();
    let argv = &argv[lead..];
    let Some(first) = argv.first() else {
        return;
    };
    add_forms(argv, f);
    let mut level: Vec<String> = argv.to_vec();
    level[0] = base(first).to_owned();
    f.argvs.push(level);
    let name = base(first).to_lowercase();
    let args = &argv[1..];
    let rest: &[String] = match name.as_str() {
        "command" => {
            if args.iter().any(|a| a == "-v" || a == "-V") {
                return;
            }
            skip_flags(args, &[])
        }
        "builtin" | "nohup" | "setsid" | "unbuffer" | "chronic" | "busybox" => {
            if args.first().is_some_and(|a| a == "--") {
                &args[1..]
            } else {
                args
            }
        }
        "exec" => skip_flags(args, &["-a"]),
        "time" => skip_flags(args, &["-o", "-f", "--output", "--format"]),
        "nice" => skip_flags(args, &["-n", "--adjustment"]),
        "ionice" => skip_flags(
            args,
            &["-c", "-n", "-p", "-P", "-u", "--class", "--classdata"],
        ),
        "sudo" | "doas" => skip_flags(
            args,
            &[
                "-u",
                "-g",
                "-C",
                "-D",
                "-h",
                "-p",
                "-r",
                "-t",
                "-U",
                "-T",
                "-R",
                "--user",
                "--group",
                "--chdir",
                "--host",
                "--prompt",
                "--role",
                "--type",
                "--other-user",
                "--command-timeout",
                "--chroot",
                "--close-from",
            ],
        ),
        "timeout" => {
            let r = skip_flags(args, &["-s", "-k", "--signal", "--kill-after"]);
            r.get(1..).unwrap_or(&[])
        }
        "stdbuf" => skip_flags(args, &["-i", "-o", "-e", "--input", "--output", "--error"]),
        "xargs" => skip_flags(
            args,
            &[
                "-a",
                "-d",
                "-E",
                "-I",
                "-L",
                "-n",
                "-P",
                "-s",
                "--arg-file",
                "--delimiter",
                "--max-lines",
                "--max-args",
                "--max-procs",
                "--max-chars",
                "--process-slot-var",
            ],
        ),
        "env" => match env_rest(args, f) {
            Some(r) => r,
            None => return,
        },
        "flock" => {
            let r = skip_flags(args, &["-w", "-E", "--timeout", "--conflict-exit-code"]);
            let r = r.get(1..).unwrap_or(&[]);
            if let Some(k) = r.iter().position(|a| a == "-c" || a == "--command") {
                if let Some(s) = r.get(k + 1) {
                    f.scripts.push(s.clone());
                }
                return;
            }
            r
        }
        "watch" => {
            let exec = args.iter().any(|a| a == "-x" || a == "--exec");
            let r = skip_flags(
                args,
                &["-n", "-d", "--interval", "--differences", "-q", "--equexit"],
            );
            if !exec {
                if !r.is_empty() {
                    f.scripts.push(r.join(" "));
                }
                return;
            }
            r
        }
        "eval" => {
            if !args.is_empty() {
                f.scripts.push(args.join(" "));
            }
            return;
        }
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "mksh" | "ash" | "yash" | "fish" => {
            shell_script(args, f);
            return;
        }
        "find" => {
            find_exec(args, &["-exec", "-execdir", "-ok", "-okdir"], f, depth);
            return;
        }
        "fd" | "fdfind" => {
            find_exec(args, &["-x", "--exec", "-X", "--exec-batch"], f, depth);
            return;
        }
        _ => return,
    };
    unwrap(rest, f, depth + 1);
}

fn is_assignment(w: &str) -> bool {
    w.split_once('=')
        .is_some_and(|(name, _)| is_name(name.trim_end_matches('+')))
}

/// Skips leading options; `with_arg` lists the options that take the next
/// word as their value (also accepted as `--opt=value` or `-oVALUE`).
fn skip_flags<'a>(args: &'a [String], with_arg: &[&str]) -> &'a [String] {
    let mut k = 0;
    while let Some(a) = args.get(k) {
        if a == "--" {
            return &args[k + 1..];
        }
        if !a.starts_with('-') || a == "-" {
            break;
        }
        if with_arg.contains(&a.as_str()) {
            k += 2;
        } else {
            k += 1;
        }
    }
    args.get(k..).unwrap_or(&[])
}

/// The command `env` runs, or `None` when it runs none (or only a split
/// string, which goes to the scripts).
fn env_rest<'a>(args: &'a [String], f: &mut Facts) -> Option<&'a [String]> {
    let mut k = 0;
    while let Some(a) = args.get(k) {
        match a.as_str() {
            "--" => {
                k += 1;
                break;
            }
            "-u" | "--unset" | "-C" | "--chdir" => k += 2,
            "-S" | "--split-string" => {
                let script = args.get(k + 1..).unwrap_or(&[]);
                if !script.is_empty() {
                    f.scripts.push(script.join(" "));
                }
                return None;
            }
            s if s.starts_with("-S") || s.starts_with("--split-string=") => {
                let first = s
                    .strip_prefix("--split-string=")
                    .or_else(|| s.strip_prefix("-S"))
                    .unwrap_or_default();
                let mut script = vec![first.to_owned()];
                script.extend(args[k + 1..].iter().cloned());
                f.scripts.push(script.join(" "));
                return None;
            }
            s if s.starts_with('-') && s != "-" => k += 1,
            "-" => k += 1,
            s if is_assignment(s) => k += 1,
            _ => break,
        }
    }
    Some(args.get(k..).unwrap_or(&[]))
}

/// `sh -c '<script>'` and friends.
fn shell_script(args: &[String], f: &mut Facts) {
    let mut has_c = false;
    let mut k = 0;
    while let Some(a) = args.get(k) {
        if a == "--" || a == "-" {
            k += 1;
            break;
        }
        if a.starts_with("--") {
            k += 1;
            continue;
        }
        if a.starts_with('-') || a.starts_with('+') {
            if a.contains('c') && a.starts_with('-') {
                has_c = true;
            }
            if matches!(a.as_str(), "-o" | "+o" | "-O" | "+O") {
                k += 1;
            }
            k += 1;
            continue;
        }
        break;
    }
    if has_c && let Some(s) = args.get(k) {
        f.scripts.push(s.clone());
    }
}

/// `find … -exec cmd … ;` (and `fd -x cmd …`): the commands it runs.
fn find_exec(args: &[String], flags: &[&str], f: &mut Facts, depth: usize) {
    let mut k = 0;
    while k < args.len() {
        if flags.contains(&args[k].as_str()) {
            let start = k + 1;
            let mut end = start;
            while end < args.len() && args[end] != ";" && args[end] != "+" {
                end += 1;
            }
            if start < end {
                unwrap(&args[start..end], f, depth + 1);
            }
            k = end + 1;
        } else {
            k += 1;
        }
    }
}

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
                if a == s || (s.len() == 2 && !a.starts_with("--") && a.starts_with(s)) {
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

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
