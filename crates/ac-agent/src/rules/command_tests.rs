use super::super::shell::parse;
use super::*;

fn first(line: &str) -> Simple {
    parse(line).commands.remove(0)
}

fn forms(line: &str) -> Vec<String> {
    facts(&first(line)).forms
}

fn v(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

#[test]
fn forms_peel_assignments_paths_and_wrappers() {
    for line in [
        " rm -rf build",
        "\\rm -rf build",
        "'rm' -rf build",
        "command rm -rf build",
        "builtin rm -rf build",
        "/bin/rm -rf build",
        "env rm -rf build",
        "env -i FOO=1 rm -rf build",
        "x=1 rm -rf build",
        "nice -n 5 rm -rf build",
        "nohup rm -rf build",
        "time -p rm -rf build",
        "sudo -u root rm -rf build",
        "timeout -s KILL 5 rm -rf build",
        "exec rm -rf build",
        "xargs -0 rm -rf build",
        "RM -rf build",
        "stdbuf -o0 rm -rf build",
        "busybox rm -rf build",
    ] {
        assert!(
            forms(line).contains(&"rm -rf build".to_owned()),
            "{line}: {:?}",
            forms(line)
        );
    }
    // `command -v` only looks a name up.
    assert!(!forms("command -v rm").contains(&"rm".to_owned()));
}

#[test]
fn strings_run_by_shells_are_scripts() {
    for (line, script) in [
        ("bash -c 'rm -rf x'", "rm -rf x"),
        ("sh -ec \"rm -rf x\"", "rm -rf x"),
        ("eval rm -rf x", "rm -rf x"),
        ("env -S 'rm -rf x'", "rm -rf x"),
        ("watch rm -rf x", "rm -rf x"),
        ("sudo bash -c 'rm -rf x'", "rm -rf x"),
    ] {
        assert_eq!(facts(&first(line)).scripts, [script], "{line}");
    }
    let f = facts(&first("find . -name '*.o' -exec rm -f {} ;"));
    assert!(f.forms.contains(&"rm -f {}".to_owned()), "{:?}", f.forms);
}

#[test]
fn risky_options() {
    for argv in [
        v(&["git", "diff", "--output=/home/u/.bashrc", "HEAD"]),
        v(&["git", "diff", "--outp=/tmp/x"]),
        v(&["git", "diff", "--no-index", "/a", "/b"]),
        v(&["git", "diff", "--ext-diff"]),
        v(&["git", "-c", "core.pager=sh", "diff"]),
        v(&["git", "-ccore.pager=sh", "diff"]),
        v(&["git", "difftool", "-y", "-x", "cmd"]),
        v(&["git", "grep", "-O", "x"]),
        v(&["git", "--exec-path=/tmp", "diff"]),
        v(&["sort", "-o", "out", "in"]),
        v(&["sort", "-oout", "in"]),
        v(&["find", ".", "-delete"]),
        v(&["find", ".", "-fprint", "x"]),
        v(&["sed", "-i", "s/a/b/", "f"]),
        v(&["sed", "--in-place=.bak", "s/a/b/", "f"]),
        v(&["tee", "out"]),
        v(&["curl", "-o", "x", "https://e.com"]),
        v(&["rg", "--pre", "cmd", "x"]),
        v(&["anything", "--output", "x"]),
    ] {
        assert!(risky_option(&argv).is_some(), "{argv:?}");
    }
    for argv in [
        v(&["git", "diff", "--stat"]),
        v(&["git", "log", "--oneline", "-c"]),
        v(&["git", "diff", "--output-indicator-new=+"]),
        v(&["git", "-C", "sub", "status"]),
        v(&["sort", "-n", "f"]),
        v(&["sed", "-n", "1,5p", "f"]),
        v(&["grep", "-o", "x", "f"]),
        v(&["ls", "-la"]),
        v(&["tee"]),
        v(&["find", ".", "-name", "*.rs"]),
    ] {
        assert_eq!(risky_option(&argv), None, "{argv:?}");
    }
}

#[test]
fn what_makes_a_command_opaque() {
    for line in [
        "ls $HOME",
        "ls > out",
        "FOO=bar",
        "a[x]=1",
        "ls *.rs",
        "*",
        "git diff -- '-x' *",
    ] {
        let c = first(line);
        let why = opaque(&c);
        if line == "git diff -- '-x' *" {
            assert_eq!(why, None, "after `--` a glob cannot be an option");
        } else {
            assert!(why.is_some(), "{line}");
        }
    }
    for line in [
        "ls src/*.rs",
        "git diff --stat",
        "FOO=1 git diff",
        "ls 2>&1",
    ] {
        assert_eq!(opaque(&first(line)), None, "{line}");
    }
}
