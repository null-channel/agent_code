//! Keeping a repository from running programs through this crate's git
//! commands.
//!
//! A repository controls its own configuration (`.git/config`, the
//! `config.worktree` of a linked worktree, and any file those include),
//! its hooks directory, `.git/info/attributes` and the `.gitattributes`
//! files in its tree. A repository someone has just cloned, or one an agent
//! has written into, must not be able to run a program or open a network
//! connection when the server takes a checkpoint, diffs, reverts, reads at
//! a checkpoint or creates and removes a worktree. Every git invocation of
//! this crate therefore runs with the overrides below, given on the command
//! line and in the environment, which take precedence over every
//! configuration file. The user's repository and its configuration are
//! never changed.
//!
//! The routes by which git can start a program, and what closes each:
//!
//! | Route | Closed by |
//! |-------|-----------|
//! | Hooks in `.git/hooks` or `core.hooksPath` (`post-checkout` from `worktree add`, `reference-transaction` from `update-ref` and `branch -D`, `post-index-change` from any index write, ...) | `core.hooksPath=/dev/null` |
//! | Hooks named in configuration (`hook.<name>.command` with `hook.<name>.event`) | `hook.<event>.enabled=false` for every event git documents ([`HOOK_EVENTS`]) |
//! | The file-system monitor (`core.fsmonitor` set to a program) | `core.fsmonitor=false` |
//! | Clean, smudge and long-running process filters (`filter.<driver>.clean`, `.smudge`, `.process`) named by a `filter` attribute | Every driver the configuration defines is listed before each command that can convert files and given empty `clean`, `smudge` and `process` and `required=false` ([`filter_overrides`]), its name passed byte for byte (a name that is not UTF-8 included); an empty command is never run |
//! | External diff (`diff.external`, `diff.<driver>.command`) and text conversion (`diff.<driver>.textconv`) | Only `diff-tree` diffs, which uses neither unless asked; it is also given `--no-ext-diff --no-textconv`, and `diff.external` is emptied |
//! | Merge drivers (`merge.<driver>.driver`) | No command of this crate merges file contents (`read-tree -m` with two trees only moves whole files) |
//! | ssh (`core.sshCommand`, `ssh.variant`), proxies (`core.gitProxy`), remote helpers (`remote.<name>.vcs`, `<helper>::` URLs, `ext::`), credential helpers | No command of this crate talks to a remote. A lazy fetch from a promisor remote in a partial clone could; `GIT_NO_LAZY_FETCH=1` turns it off, and an empty `GIT_ALLOW_PROTOCOL` refuses every transport, overriding any `protocol.*.allow`. `credential.helper` is emptied |
//! | askpass (`core.askPass`, `SSH_ASKPASS`), editor (`core.editor`, `sequence.editor`), pager (`core.pager`, `pager.<cmd>`) | `GIT_ASKPASS` set and empty, `GIT_EDITOR` and `GIT_SEQUENCE_EDITOR` `:` (which git never runs), `GIT_PAGER=cat` and standard output never a terminal |
//! | Submodules (`submodule.recurse`, recursion into a submodule's own repository and its own configuration) | `submodule.recurse=false`; `status` is given `--ignore-submodules=dirty` so it does not run inside them; `add -A`, which has no such option, gets placeholder ids for populated submodules so it never runs `git status` in one (`gitlink.rs`). A submodule's own configuration is not covered by the filter overrides, so no command may run git inside one |
//! | Automatic maintenance (`gc.auto`, `maintenance.auto`, which can run `pre-auto-gc` and `gc.recentObjectsHook`) | `gc.auto=0`, `maintenance.auto=false` |
//! | Signing (`gpg.program`, `gpg.ssh.defaultKeyCommand`) | `commit-tree --no-gpg-sign` and `commit.gpgSign=false` |
//! | Aliases | Never used: git does not let an alias replace a built-in command, and only built-in commands are run |
//! | Includes (`include.path`, `includeIf`) | They only read files. The filter list is taken from the configuration as git reads it, includes followed, in the same directory as the command, so a driver defined in an included file is overridden too |
//! | Replacement objects (`refs/replace/`) | Not a program, but they could make a checkpoint read as other content: `GIT_NO_REPLACE_OBJECTS=1` |
//!
//! Inherited `GIT_*` variables (`GIT_EXTERNAL_DIFF`, `GIT_SSH_COMMAND`,
//! `GIT_CONFIG_PARAMETERS`, ...) are removed before any of this; see
//! `git.rs`.
//!
//! What this changes for a person: a repository that relies on a filter
//! driver (Git LFS and other large-file extensions, `git-crypt`, keyword
//! expansion filters) gets checkpoints that hold its files exactly as they
//! are on disk, not as the filter would store them. For an LFS file that is
//! the large file itself rather than its small pointer, so a checkpoint of
//! such a repository can take more space in the object store, and a revert
//! writes the bytes the checkpoint recorded without running the smudge
//! filter. Diffs between checkpoints show those bytes too. A session
//! worktree is checked out without filters, so an LFS file in a new
//! worktree is its pointer until the user runs `git lfs checkout` (or the
//! matching command of their extension) there. Line-ending conversion
//! (`text`, `eol`, `core.autocrlf`), `ident` and `working-tree-encoding` run
//! no program and stay as git does them.
//!
//! One gap is left by design: the filter list is read just before each
//! command, so a process that rewrites the repository's configuration in
//! the moment between the two could add a driver the command has not
//! overridden. That needs write access to `.git` while the server works,
//! which an agent is refused separately; a cloned repository has no
//! configuration of its own.

use std::ffi::OsString;

/// Every hook event in githooks(5) of git 2.56, plus the file-system
/// monitor's. Each is switched off with `hook.<event>.enabled=false`, which
/// also stops hooks configured by name for that event.
pub(crate) const HOOK_EVENTS: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
];

/// The file that stands for "nothing".
pub(crate) const NULL_DEVICE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

/// Configuration given with `-c` to every invocation.
pub(crate) fn config_args() -> Vec<OsString> {
    let fixed = [
        format!("core.hooksPath={NULL_DEVICE}"),
        "core.fsmonitor=false".to_owned(),
        "core.askPass=".to_owned(),
        "core.editor=:".to_owned(),
        "sequence.editor=:".to_owned(),
        "core.pager=cat".to_owned(),
        "credential.helper=".to_owned(),
        "diff.external=".to_owned(),
        "submodule.recurse=false".to_owned(),
        "gc.auto=0".to_owned(),
        "maintenance.auto=false".to_owned(),
        "commit.gpgSign=false".to_owned(),
        "protocol.allow=never".to_owned(),
    ];
    let hooks = HOOK_EVENTS
        .iter()
        .map(|e| format!("hook.{e}.enabled=false"));
    let mut args = Vec::new();
    for c in fixed.into_iter().chain(hooks) {
        args.push(OsString::from("-c"));
        args.push(OsString::from(c));
    }
    args
}

/// Environment set for every invocation, after inherited `GIT_*` variables
/// are removed.
pub(crate) const ENV: &[(&str, &str)] = &[
    // Set and empty: no askpass program, and `SSH_ASKPASS` is not consulted.
    ("GIT_ASKPASS", ""),
    ("GIT_EDITOR", ":"),
    ("GIT_SEQUENCE_EDITOR", ":"),
    // Set and empty: every transport is refused, whatever `protocol.*`
    // says.
    ("GIT_ALLOW_PROTOCOL", ""),
    ("GIT_PROTOCOL_FROM_USER", "0"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
];

/// The arguments that list the configured filter drivers, NUL-separated.
pub(crate) const LIST_FILTERS: &[&str] =
    &["config", "-z", "--name-only", "--get-regexp", r"^filter\."];

/// The driver names in the output of [`LIST_FILTERS`]: the subsection of
/// every `filter.<driver>.<key>`, in order, without repeats. A driver name
/// may hold dots, so the key is split off at the last one. Names are kept
/// as bytes: a configuration file may name a driver with bytes that are not
/// UTF-8, and a name changed in any way would not override it.
pub(crate) fn parse_filter_drivers(out: &[u8]) -> Vec<Vec<u8>> {
    let mut drivers: Vec<Vec<u8>> = Vec::new();
    for name in out.split(|b| *b == 0) {
        let Some(rest) = name.strip_prefix(b"filter.") else {
            continue;
        };
        let Some(dot) = rest.iter().rposition(|b| *b == b'.') else {
            continue;
        };
        let driver = &rest[..dot];
        if !drivers.iter().any(|d| d == driver) {
            drivers.push(driver.to_vec());
        }
    }
    drivers
}

/// `bytes` as an environment value; `None` where the platform cannot carry
/// them unchanged (bytes that are not UTF-8 outside Unix).
fn os_bytes(bytes: Vec<u8>) -> Option<OsString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(OsString::from_vec(bytes))
    }
    #[cfg(not(unix))]
    {
        String::from_utf8(bytes).ok().map(OsString::from)
    }
}

/// The `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>`
/// variables that empty every listed driver. The environment form is used
/// because a driver name may contain `=`, which `-c` would misread. `None`
/// when a name cannot be passed unchanged; the command must then not run.
pub(crate) fn filter_overrides(drivers: &[Vec<u8>]) -> Option<Vec<(OsString, OsString)>> {
    let mut pairs = Vec::new();
    for d in drivers {
        for (key, value) in [
            ("clean", ""),
            ("smudge", ""),
            ("process", ""),
            ("required", "false"),
        ] {
            let mut name = b"filter.".to_vec();
            name.extend_from_slice(d);
            name.push(b'.');
            name.extend_from_slice(key.as_bytes());
            pairs.push((os_bytes(name)?, value));
        }
    }
    let mut env = vec![(
        OsString::from("GIT_CONFIG_COUNT"),
        OsString::from(pairs.len().to_string()),
    )];
    for (i, (k, v)) in pairs.into_iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{i}").into(), k));
        env.push((format!("GIT_CONFIG_VALUE_{i}").into(), v.into()));
    }
    Some(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drivers_are_parsed_with_dots_and_equals() {
        let out = b"filter.lfs.clean\0filter.lfs.smudge\0filter.a.b=c.process\0filter.nokey\0filter.\xff.clean\0";
        assert_eq!(
            parse_filter_drivers(out),
            vec![b"lfs".to_vec(), b"a.b=c".to_vec(), b"\xff".to_vec()]
        );
    }

    #[test]
    fn overrides_cover_each_key() {
        let env = filter_overrides(&[b"x".to_vec()]).unwrap();
        assert_eq!(env[0], ("GIT_CONFIG_COUNT".into(), "4".into()));
        assert_eq!(env.len(), 9);
        assert!(env.contains(&("GIT_CONFIG_KEY_2".into(), "filter.x.process".into())));
        assert!(env.contains(&("GIT_CONFIG_VALUE_3".into(), "false".into())));
    }
}
