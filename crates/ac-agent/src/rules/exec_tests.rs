//! The command bypasses of the first security review (SEC-B-2 and SEC-B-3),
//! and near misses that must still be allowed.

use std::path::Path;

use ac_protocol::model::PermissionMode;

use super::super::{Effect, Layer, Rule, RuleAction, RuleSet};

fn set(mode: PermissionMode, layer: Layer, rules: &[(&str, Effect)]) -> RuleSet {
    let root = Path::new("/work/proj");
    let mut s = RuleSet::for_mode(&mode, root);
    let rules: Vec<Rule> = rules
        .iter()
        .map(|(r, e)| Rule::new(RuleAction::Execute, *r, *e))
        .collect();
    s.push_layer(layer, &rules, root);
    s
}

fn ev(s: &RuleSet, line: &str) -> Effect {
    s.evaluate(RuleAction::Execute, line).effect
}

#[test]
fn a_prefix_allow_cannot_be_stretched() {
    for mode in [PermissionMode::Ask, PermissionMode::Plan] {
        let s = set(
            mode.clone(),
            Layer::Agent,
            &[("git diff*", Effect::Allow), ("ls*", Effect::Allow)],
        );
        for line in [
            // Shell tricks the review ran.
            "git diff --stat ${x:=\\$\\(touch\\ pwnA\\)}${x@P}",
            "ls ${y:=a\\[\\$\\(touch\\ pwnB\\)\\]}$[y]",
            "ls >&2'x'",
            // Arguments that write, read or run.
            "git difftool -y -x 'touch pwn'",
            "git diff --output=/home/u/.bashrc HEAD",
            "git diff --out=/home/u/.bashrc HEAD",
            "git diff --no-index ~/.ssh/id_ed25519 /dev/null",
            "git diff --ext-diff",
            "git -c core.pager='sh -c x' diff",
            // Everything else a bash line can do.
            "git diff; rm -rf ~",
            "git diff\nrm -rf ~",
            "git diff & rm -rf ~",
            "git diff $(rm -rf ~)",
            "git diff `rm -rf ~`",
            "git diff \"$(rm -rf ~)\"",
            "git diff <(rm -rf ~)",
            "git diff > /etc/profile",
            "git diff >> ~/.bashrc",
            "git diff 2> err",
            "GIT_EXTERNAL_DIFF=./x git diff",
            "PATH=/tmp/evil; git diff",
            "y='a[$(touch pwn)]'; z[y]=1; ls",
            "ls $HOME",
            "ls *",
            "ls -- $(id)",
            "git diff \\\n; rm x",
            "case x in *) rm x;; esac; git diff",
            "f() { rm x; }; git diff",
            "git diff 'unclosed",
            "git diff <<EOF\n$(rm -rf ~)\nEOF",
        ] {
            assert_ne!(ev(&s, line), Effect::Allow, "{mode:?}: {line}");
        }
    }
}

#[test]
fn in_plan_mode_what_a_pattern_cannot_cover_is_refused() {
    let s = set(
        PermissionMode::Plan,
        Layer::Agent,
        &[("git diff*", Effect::Allow)],
    );
    assert_eq!(ev(&s, "git diff --output=/tmp/x"), Effect::Deny);
    assert_eq!(ev(&s, "git diff > out"), Effect::Deny);
    assert_eq!(ev(&s, "git diff; make"), Effect::Deny);
    assert_eq!(ev(&s, "git diff --stat"), Effect::Allow);
}

#[test]
fn near_misses_stay_allowed() {
    let s = set(
        PermissionMode::Ask,
        Layer::User,
        &[
            ("git diff*", Effect::Allow),
            ("git status", Effect::Allow),
            ("ls*", Effect::Allow),
            ("grep *", Effect::Allow),
            ("cargo test*", Effect::Allow),
            ("echo *", Effect::Allow),
            ("sort *", Effect::Allow),
        ],
    );
    for line in [
        "git diff",
        "git diff --stat",
        " git diff --stat ",
        "git diff HEAD~1 -- src/main.rs",
        "git diff --output-indicator-new=+",
        "git diff --color=always | grep -n foo",
        "git diff 2>&1",
        "git diff 2>/dev/null",
        "git diff >/dev/null 2>&1",
        "git diff | git diff",
        "git status && git diff",
        "git \"diff\" --stat",
        "ls -la",
        "ls src/*.rs",
        "ls -- *.rs",
        "grep -rn 'a.*b' src",
        "grep -o x f",
        "cargo test -p ac-agent 2>&1 | grep 'test result'",
        "echo 'a $b'",
        "echo done # $(not a command)",
        "if git diff --quiet; then echo same; fi",
        "sort -n f",
    ] {
        assert_eq!(ev(&s, line), Effect::Allow, "{line}");
    }
    // A pattern ending in a word does not reach longer words.
    assert_eq!(ev(&s, "git difftool"), Effect::Ask);
    assert_eq!(ev(&s, "lsblk"), Effect::Ask);
    // A pattern that spells the risky argument out allows it.
    let s = set(
        PermissionMode::Ask,
        Layer::User,
        &[("sort -o sorted.txt *", Effect::Allow)],
    );
    assert_eq!(ev(&s, "sort -o sorted.txt in.txt"), Effect::Allow);
}

#[test]
fn a_deny_cannot_be_sidestepped() {
    for (mode, layer, allow) in [
        (PermissionMode::FullAccess, Layer::User, None),
        (PermissionMode::Ask, Layer::User, Some("*")),
    ] {
        let mut rules = Vec::new();
        if let Some(a) = allow {
            rules.push((a, Effect::Allow));
        }
        rules.push(("rm *", Effect::Deny));
        let s = set(mode, layer, &rules);
        for line in [
            "rm -rf build",
            " rm -rf build",
            "\trm -rf build",
            "\\rm -rf build",
            "'rm' -rf build",
            "\"rm\" -rf build",
            "r\\m -rf build",
            "command rm -rf build",
            "builtin rm -rf build",
            "/bin/rm -rf build",
            "/usr/bin/rm -rf build",
            "../../bin/rm -rf build",
            "env rm -rf build",
            "env -i PATH=/bin rm -rf build",
            "x=1 rm -rf build",
            "x=1 y=2 rm -rf build",
            "sudo rm -rf build",
            "nice -n 10 rm -rf build",
            "nohup rm -rf build &",
            "time rm -rf build",
            "timeout 5 rm -rf build",
            "exec rm -rf build",
            "xargs rm -rf build < list",
            "echo build | xargs rm -rf",
            "find . -name x -exec rm -rf {} ;",
            "bash -c 'rm -rf build'",
            "sh -c \"cd x && rm -rf build\"",
            "eval 'rm -rf build'",
            "echo $(rm -rf build)",
            "echo `rm -rf build`",
            "ls; rm -rf build",
            "(rm -rf build)",
            "{ rm -rf build; }",
            "if true; then rm -rf build; fi",
            "RM -rf build",
            "ls && \\\nrm -rf build",
        ] {
            assert_eq!(ev(&s, line), Effect::Deny, "{line}");
        }
        // Not a deny: other commands, and `rm` as an argument.
        assert_eq!(ev(&s, "ls -la"), Effect::Allow);
        assert_eq!(ev(&s, "echo rm -rf build"), Effect::Allow);
        assert_eq!(ev(&s, "git rm --cached x"), Effect::Allow);
    }
}

#[test]
fn an_unreadable_line_does_not_slip_past_a_deny() {
    let s = set(
        PermissionMode::FullAccess,
        Layer::User,
        &[("rm *", Effect::Deny)],
    );
    // What can still be read is checked; the rest asks.
    assert_eq!(ev(&s, "case x in *) rm -rf build;; esac"), Effect::Deny);
    assert_eq!(ev(&s, "f() { rm -rf build; }; f"), Effect::Deny);
    assert_eq!(ev(&s, "echo 'rm -rf build"), Effect::Ask);
    assert_eq!(ev(&s, "case x in *) echo hi;; esac"), Effect::Ask);
    // Without guard rails, full access runs what bash runs.
    let s = set(PermissionMode::FullAccess, Layer::User, &[]);
    assert_eq!(ev(&s, "case x in *) echo hi;; esac"), Effect::Allow);
    assert_eq!(ev(&s, "echo $(date) > out.txt"), Effect::Allow);
}

#[test]
fn an_explicit_ask_is_not_sidestepped_either() {
    let s = set(
        PermissionMode::FullAccess,
        Layer::User,
        &[("git push*", Effect::Ask)],
    );
    assert_eq!(ev(&s, "git push origin main"), Effect::Ask);
    assert_eq!(ev(&s, "command git push origin main"), Effect::Ask);
    assert_eq!(ev(&s, "x=1 /usr/bin/git push"), Effect::Ask);
    assert_eq!(ev(&s, "git status"), Effect::Allow);
}
