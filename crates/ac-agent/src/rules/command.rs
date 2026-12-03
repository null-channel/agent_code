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
//! [`risky_option`] (in [`super::risky`]) names arguments that turn a
//! reading command into one that writes files or runs other commands; a
//! pattern allow such as `git diff*` does not cover them.

pub(crate) use super::risky::risky_option;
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

/// True when the program a command runs cannot be told from its text: the
/// command word holds an expansion, a substitution or a glob or brace
/// pattern (`$(echo rm)`, `${x}rm`, `/bin/r?`, `{rm,x}`), or a wrapper or
/// shell string (`env`, `xargs`, `bash -c`, `eval`, `find -exec`) is given
/// such a word. No deny rule can be checked against it.
pub(crate) fn runs_unknown(cmd: &Simple, f: &Facts) -> bool {
    let lead = cmd.words.iter().take_while(|w| w.assign).count();
    let Some(first) = cmd.words.get(lead) else {
        return false;
    };
    if first.dynamic || first.glob {
        return true;
    }
    let wraps = f.argvs.len() > 1 || !f.scripts.is_empty();
    wraps && cmd.words[lead..].iter().any(|w| w.dynamic || w.glob)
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

pub(crate) fn base(word: &str) -> &str {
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
        "setsid" => skip_flags(args, &[]),
        "chroot" => {
            let r = skip_flags(args, &["--userspec", "--groups"]);
            r.get(1..).unwrap_or(&[])
        }
        "strace" | "ltrace" => skip_flags(
            args,
            &[
                "-o", "-e", "-p", "-s", "-u", "-E", "-a", "-b", "-I", "-O", "-S", "-X", "-P", "-n",
                "-l", "-L", "-x",
            ],
        ),
        "su" | "runuser" | "script" => {
            let takes_command = |a: &String| {
                a == "--command" || (a.starts_with('-') && !a.starts_with("--") && a.ends_with('c'))
            };
            if let Some(k) = args.iter().position(takes_command)
                && let Some(s) = args.get(k + 1)
            {
                f.scripts.push(s.clone());
            } else if let Some(s) = args.iter().find_map(|a| a.strip_prefix("--command=")) {
                f.scripts.push(s.to_owned());
            }
            return;
        }
        "builtin" | "nohup" | "unbuffer" | "chronic" | "busybox" => {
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
        "xargs" => {
            let r = skip_flags(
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
            );
            // xargs adds its input as arguments: `xargs rm` runs `rm FILE`.
            let mut with_input = r.to_vec();
            with_input.push("{}".to_owned());
            unwrap(&with_input, f, depth + 1);
            r
        }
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
        } else if !a.starts_with("--") && cluster_takes_next(a, with_arg) {
            // `-iu root`: the last letter of the cluster takes the next word.
            k += 2;
        } else {
            k += 1;
        }
    }
    args.get(k..).unwrap_or(&[])
}

/// For a cluster of short options (`-iu`), whether the first letter that
/// takes a value is the last one, so the value is the next word.
fn cluster_takes_next(a: &str, with_arg: &[&str]) -> bool {
    for (n, c) in a.char_indices().skip(1) {
        let takes = with_arg
            .iter()
            .any(|o| o.len() == 2 && o.starts_with('-') && o.ends_with(c));
        if takes {
            return n + c.len_utf8() == a.len();
        }
    }
    false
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
            s if s.starts_with("-") && !s.starts_with("--") && s.len() > 2 => {
                // A cluster such as `-iu NAME`, `-iS 'cmd'` or `-iuNAME`.
                let mut step = 1;
                for (n, c) in s.char_indices().skip(1) {
                    let rest = &s[n + c.len_utf8()..];
                    match c {
                        'u' | 'C' => {
                            if rest.is_empty() {
                                step = 2;
                            }
                            break;
                        }
                        'S' => {
                            let mut script = Vec::new();
                            if !rest.is_empty() {
                                script.push(rest.to_owned());
                            }
                            script.extend(args[k + 1..].iter().cloned());
                            f.scripts.push(script.join(" "));
                            return None;
                        }
                        _ => {}
                    }
                }
                k += step;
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
                // `fd -x cmd` adds the path when the command names none.
                let mut argv = args[start..end].to_vec();
                if !argv.iter().any(|a| a.contains("{}")) {
                    argv.push("{}".to_owned());
                }
                unwrap(&argv, f, depth + 1);
            }
            k = end + 1;
        } else {
            k += 1;
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
