use std::os::unix::fs::PermissionsExt;
use std::time::Instant;

use super::*;

/// What a stand-in shell does with the question: finds it after `-c` and
/// runs it with `/bin/sh`, as a shell would after its startup files.
const ANSWER: &str = r#"while [ "$1" != "-c" ]; do shift; done
exec /bin/sh -c "$2""#;

/// A stand-in shell named `name`: a script whose `body` plays the startup
/// files. Nobody's real startup files are read by these tests.
fn fake_shell(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// `resolve`, again when the script could not be run because another test's
/// child still held it open for writing for a moment.
async fn ask(shell: &Path, timeout: Duration) -> Result<EnvVars, ShellEnvError> {
    loop {
        match resolve(shell, timeout).await {
            Err(ShellEnvError::Run { reason, .. }) if reason.contains("Text file busy") => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            other => return other,
        }
    }
}

fn value<'a>(vars: &'a EnvVars, name: &str) -> Option<&'a str> {
    vars.iter()
        .find(|(k, _)| k.as_os_str() == name)
        .map(|(_, v)| v.to_str().unwrap())
}

fn alive(pid: &str) -> bool {
    // A process that was killed and not reaped yet is not running either.
    match std::fs::read_to_string(format!("/proc/{}/stat", pid.trim())) {
        Ok(stat) => !stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        Err(_) => false,
    }
}

async fn gone_within(pid: &str, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    while alive(pid) {
        if Instant::now() > until {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    true
}

#[tokio::test]
async fn a_login_interactive_shell_is_asked_and_what_its_startup_files_set_is_taken() {
    let dir = tempfile::tempdir().unwrap();
    let shell = fake_shell(
        dir.path(),
        "zsh",
        &format!(
            r#"echo "$*" > "$0.args"
echo "a startup file prints this first"
PATH="/home/me/.local/bin:$PATH"; export PATH
FROM_RC="two
lines = here"; export FROM_RC
SAW="$AGENTCODE_RESOLVING_ENVIRONMENT"; export SAW
OLDPWD=/somewhere; export OLDPWD
{ANSWER}"#
        ),
    );
    let vars = ask(&shell, Duration::from_secs(20)).await.unwrap();
    assert!(
        value(&vars, "PATH")
            .unwrap()
            .starts_with("/home/me/.local/bin:"),
        "{vars:?}"
    );
    assert_eq!(value(&vars, "FROM_RC"), Some("two\nlines = here"));
    // The startup files could tell they were not a terminal's…
    assert_eq!(value(&vars, "SAW"), Some("1"));
    // …and neither that nor what describes the one shell is passed on.
    for own in SHELL_OWN {
        assert_eq!(value(&vars, own), None, "{own}");
    }
    let args = std::fs::read_to_string(shell.with_extension("args")).unwrap();
    assert!(args.starts_with("-l -i -c printf "), "{args}");
}

#[tokio::test]
async fn a_plain_shell_is_asked_as_a_login_shell_only() {
    let dir = tempfile::tempdir().unwrap();
    let shell = fake_shell(
        dir.path(),
        "sh",
        &format!("echo \"$*\" > \"$0.args\"\n{ANSWER}"),
    );
    let vars = ask(&shell, Duration::from_secs(20)).await.unwrap();
    assert!(value(&vars, "PATH").is_some());
    let args = std::fs::read_to_string(shell.with_extension("args")).unwrap();
    assert!(args.starts_with("-l -c printf "), "{args}");
}

#[tokio::test]
async fn a_shell_that_does_not_answer_in_time_is_stopped_with_what_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let shell = fake_shell(
        dir.path(),
        "bash",
        "sleep 60 &\necho $! > \"$0.child\"\necho $$ > \"$0.pid\"\nwait",
    );
    let started = Instant::now();
    let err = ask(&shell, Duration::from_millis(300)).await.unwrap_err();
    assert!(matches!(err, ShellEnvError::Timeout { .. }), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(10));
    let pid = std::fs::read_to_string(shell.with_extension("pid")).unwrap();
    let child = std::fs::read_to_string(shell.with_extension("child")).unwrap();
    assert!(
        gone_within(&pid, Duration::from_secs(10)).await,
        "the shell"
    );
    assert!(
        gone_within(&child, Duration::from_secs(10)).await,
        "what the shell started"
    );
}

#[tokio::test]
async fn an_answer_is_enough_even_when_something_keeps_the_output_open() {
    let dir = tempfile::tempdir().unwrap();
    // The background program inherits the shell's output and outlives it.
    let shell = fake_shell(
        dir.path(),
        "zsh",
        r#"sleep 60 &
echo $! > "$0.child"
while [ "$1" != "-c" ]; do shift; done
/bin/sh -c "$2""#,
    );
    let started = Instant::now();
    let vars = ask(&shell, Duration::from_secs(30)).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(value(&vars, "PATH").is_some());
    // What the startup file left running goes with the shell's session.
    let child = std::fs::read_to_string(shell.with_extension("child")).unwrap();
    assert!(gone_within(&child, Duration::from_secs(10)).await);
}

#[tokio::test]
async fn a_shell_that_cannot_be_asked_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let limit = Duration::from_secs(20);

    let unknown = fake_shell(dir.path(), "nu", ANSWER);
    let err = ask(&unknown, limit).await.unwrap_err();
    assert!(matches!(err, ShellEnvError::UnknownShell(_)), "{err:?}");

    let err = ask(&dir.path().join("missing").join("zsh"), limit)
        .await
        .unwrap_err();
    assert!(matches!(err, ShellEnvError::Run { .. }), "{err:?}");

    // A startup file that replaces the shell with something else.
    let silent = fake_shell(dir.path(), "fish", "echo hello; exit 0");
    let err = ask(&silent, limit).await.unwrap_err();
    assert!(matches!(err, ShellEnvError::NoAnswer(_)), "{err:?}");

    let no_path = fake_shell(dir.path(), "ksh", &format!("unset PATH\n{ANSWER}"));
    let err = ask(&no_path, limit).await.unwrap_err();
    assert!(matches!(err, ShellEnvError::NoPath(_)), "{err:?}");
}

#[tokio::test]
async fn the_shell_is_asked_once() {
    let dir = tempfile::tempdir().unwrap();
    let shell = fake_shell(
        dir.path(),
        "zsh",
        &format!("echo run >> \"$0.runs\"\nFROM_RC=1; export FROM_RC\n{ANSWER}"),
    );
    let env = loop {
        // See `ask`: the one case where asking again is right.
        let env = ShellEnv::of_shell(shell.clone(), Duration::from_secs(20));
        match env.get().await {
            Resolved::Own { why: Some(why) } if why.contains("Text file busy") => {}
            _ => break env,
        }
    };
    let runs = || std::fs::read_to_string(shell.with_extension("runs")).unwrap();
    let before = runs();
    assert!(!before.is_empty());
    assert_eq!(value(env.get().await.vars().unwrap(), "FROM_RC"), Some("1"));
    // A copy of the handle shares the answer.
    assert!(env.clone().get().await.vars().is_some());
    assert_eq!(runs(), before);
}

#[tokio::test]
async fn without_a_usable_shell_the_apps_own_environment_is_used() {
    // Turned off: nothing is run and there is nothing to report.
    let off = ShellEnv::configured(Some(OsStr::new("0")), Some("/bin/zsh".into()));
    assert!(matches!(off.get().await, Resolved::Own { why: None }));
    assert!(matches!(
        ShellEnv::own().get().await,
        Resolved::Own { why: None }
    ));

    let none = ShellEnv::configured(None, None);
    match none.get().await {
        Resolved::Own { why: Some(why) } => assert!(why.contains("no login shell"), "{why}"),
        other => panic!("{other:?}"),
    }

    let dir = tempfile::tempdir().unwrap();
    let broken = ShellEnv::configured(
        Some(OsStr::new("1")),
        Some(dir.path().join("missing").join("zsh")),
    );
    let resolved = broken.get().await;
    assert!(resolved.vars().is_none());
    match resolved {
        Resolved::Own { why: Some(why) } => assert!(why.contains("cannot run"), "{why}"),
        other => panic!("{other:?}"),
    }
}

/// A stand-in that counts its runs in `<shell>.runs` and answers only from
/// its `answers_from`-th run on.
fn slow_starter(dir: &Path, answers_from: usize) -> PathBuf {
    fake_shell(
        dir,
        "zsh",
        &format!(
            r#"echo run >> "$0.runs"
[ "$(wc -l < "$0.runs")" -ge {answers_from} ] || exit 0
{ANSWER}"#
        ),
    )
}

fn runs(shell: &Path) -> usize {
    std::fs::read_to_string(shell.with_extension("runs"))
        .unwrap()
        .lines()
        .count()
}

#[tokio::test]
async fn a_shell_that_did_not_answer_is_asked_once_more_the_next_time() {
    let dir = tempfile::tempdir().unwrap();
    let shell = slow_starter(dir.path(), 2);
    // Written a while before it is run: see `ask`.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let env = ShellEnv::of_shell(shell.clone(), Duration::from_secs(20));
    match env.get().await {
        Resolved::Own { why: Some(why) } => {
            assert!(why.contains("did not print its environment"), "{why}");
        }
        other => panic!("{other:?}"),
    }
    // The failure was not kept: the next program started gets the answer.
    assert!(env.get().await.vars().is_some());
    assert!(env.get().await.vars().is_some());
    assert_eq!(runs(&shell), 2);
}

#[tokio::test]
async fn a_shell_that_never_answers_is_not_asked_a_third_time() {
    let dir = tempfile::tempdir().unwrap();
    let shell = slow_starter(dir.path(), 99);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let env = ShellEnv::of_shell(shell.clone(), Duration::from_secs(20));
    for _ in 0..4 {
        assert!(matches!(env.get().await, Resolved::Own { why: Some(_) }));
    }
    assert_eq!(runs(&shell), 2);

    // A shell that cannot be asked at all is settled the first time.
    let unknown = ShellEnv::of_shell(fake_shell(dir.path(), "nu", ANSWER), TIMEOUT);
    for _ in 0..3 {
        match unknown.get().await {
            Resolved::Own { why: Some(why) } => assert!(why.contains("knows how to ask"), "{why}"),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(unknown.failures.load(Ordering::SeqCst), 0);
}

#[test]
fn the_answer_is_what_is_between_the_markers() {
    let m = b"__m__";
    let out = b"noise\n__m__A=1\0B=x=y\0NOEQUALS\0=novalue\0_=/usr/bin/env\0SHLVL=2\0C=\xff\xfe\0D=\0__m__trailing";
    let vars = parse(out, m).unwrap();
    let names: Vec<_> = vars.iter().map(|(k, _)| k.to_str().unwrap()).collect();
    assert_eq!(names, ["A", "B", "C", "D"]);
    assert_eq!(vars[1].1, "x=y");
    assert_eq!(vars[2].1.as_bytes(), b"\xff\xfe");
    assert_eq!(vars[3].1, "");

    assert!(parse(b"__m__A=1\0", m).is_none(), "no closing marker");
    assert!(parse(b"A=1\0", m).is_none());
    assert_eq!(parse(b"__m____m__", m).unwrap(), EnvVars::new());
}

#[test]
fn only_shells_whose_syntax_the_question_is_in_are_asked() {
    assert_eq!(
        flags_for(Path::new("/usr/bin/zsh")),
        Some(&["-l", "-i"][..])
    );
    assert_eq!(flags_for(Path::new("/bin/bash")), Some(&["-l", "-i"][..]));
    assert_eq!(
        flags_for(Path::new("/usr/bin/fish")),
        Some(&["-l", "-i"][..])
    );
    assert_eq!(flags_for(Path::new("/bin/sh")), Some(&["-l"][..]));
    assert_eq!(flags_for(Path::new("/usr/bin/nu")), None);
    assert_eq!(flags_for(Path::new("/usr/bin/pwsh")), None);
    assert_eq!(flags_for(Path::new("/")), None);
}
