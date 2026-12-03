//! Protected paths (SEC-B-1, SEC-B-7) and case-folded path denies.

use std::path::{Path, PathBuf};

use ac_protocol::model::PermissionMode;

use super::super::{Effect, Layer, Rule, RuleAction, RuleSet};

const ROOT: &str = "/work/proj";

fn set(mode: PermissionMode, layers: &[(Layer, Rule)]) -> RuleSet {
    let root = Path::new(ROOT);
    let mut s = RuleSet::for_mode(&mode, root);
    s.protect(&[
        PathBuf::from("/home/u/.config/agentcode"),
        PathBuf::from("/home/u/.local/state/agentcode"),
    ]);
    for (l, r) in layers {
        s.push_layer(*l, std::slice::from_ref(r), root);
    }
    s
}

fn edit(s: &RuleSet, p: &str) -> Effect {
    s.evaluate(RuleAction::Edit, p).effect
}

fn read(s: &RuleSet, p: &str) -> Effect {
    s.evaluate(RuleAction::Read, p).effect
}

const PROTECTED_WRITES: &[&str] = &[
    "/work/proj/.git/config",
    "/work/proj/.git/hooks/pre-commit",
    "/work/proj/.git",
    "/work/proj/.GIT/config",
    "/work/proj/sub/module/.git/config",
    "/work/proj/.agentcode/config.toml",
    "/work/proj/.agentcode/agents/reviewer.md",
    "/work/proj/AGENTS.md",
    "/home/u/.config/agentcode/config.toml",
    "/home/u/.config/agentcode/agents/x.md",
    "/home/u/.local/state/agentcode/native/rules/abc.json",
    "/elsewhere/.git/hooks/post-checkout",
];

#[test]
fn accept_edits_and_broad_allows_ask_for_protected_writes() {
    let broad = [
        (
            Layer::User,
            Rule::new(RuleAction::Edit, "/**", Effect::Allow),
        ),
        (
            Layer::Agent,
            Rule::new(RuleAction::Edit, "**", Effect::Allow),
        ),
    ];
    for layers in [&[][..], &broad[..]] {
        let s = set(PermissionMode::AcceptEdits, layers);
        for p in PROTECTED_WRITES {
            assert_eq!(edit(&s, p), Effect::Ask, "{p}");
        }
        // Near misses: ordinary files, including look-alikes.
        for p in [
            "/work/proj/src/main.rs",
            "/work/proj/.gitignore",
            "/work/proj/.gitattributes",
            "/work/proj/.github/workflows/ci.yml",
            "/work/proj/docs/AGENTS.md",
            "/work/proj/my.git/x",
            "/work/proj/agentcode/x",
        ] {
            assert_eq!(edit(&s, p), Effect::Allow, "{p}");
        }
    }
}

#[test]
fn plan_mode_refuses_them_and_full_access_allows_them() {
    let s = set(PermissionMode::Plan, &[]);
    for p in PROTECTED_WRITES {
        assert_eq!(edit(&s, p), Effect::Deny, "{p}");
    }
    let s = set(PermissionMode::FullAccess, &[]);
    for p in PROTECTED_WRITES {
        assert_eq!(edit(&s, p), Effect::Allow, "{p}");
    }
}

#[test]
fn a_rule_that_names_the_protected_part_lifts_it() {
    let user = Rule::new(RuleAction::Edit, "**/.git/hooks/**", Effect::Allow);
    let s = set(PermissionMode::AcceptEdits, &[(Layer::User, user.clone())]);
    assert_eq!(edit(&s, "/work/proj/.git/hooks/pre-commit"), Effect::Allow);
    assert_eq!(edit(&s, "/work/proj/.git/config"), Effect::Ask);
    // A person's exact answer counts; an agent file's rule does not.
    let saved = Rule::exact(RuleAction::Edit, "/work/proj/.git/config", Effect::Allow);
    let s = set(PermissionMode::Ask, &[(Layer::Saved, saved)]);
    assert_eq!(edit(&s, "/work/proj/.git/config"), Effect::Allow);
    let s = set(PermissionMode::Ask, &[(Layer::Agent, user)]);
    assert_eq!(edit(&s, "/work/proj/.git/hooks/pre-commit"), Effect::Ask);
}

/// An agent file's rules never lift the protection on git's directory or
/// on `.agentcode`, however they name it, in any mode short of
/// `full_access`; only the user's configuration or a person's answer can.
#[test]
fn an_agent_file_cannot_remove_the_protection_on_git_or_agentcode() {
    let named = [
        Rule::new(RuleAction::Edit, ".git/**", Effect::Allow),
        Rule::new(RuleAction::Edit, "**/.git/**", Effect::Allow),
        Rule::new(RuleAction::Edit, "/work/proj/.git/config", Effect::Allow),
        Rule::new(RuleAction::Edit, ".agentcode/**", Effect::Allow),
        Rule::new(RuleAction::Edit, "**/.agentcode/**", Effect::Allow),
        Rule::exact(
            RuleAction::Edit,
            "/work/proj/.agentcode/agents/reviewer.md",
            Effect::Allow,
        ),
        Rule::new(RuleAction::Edit, "/**", Effect::Allow),
        Rule::new(RuleAction::Read, ".git/**", Effect::Allow),
        Rule::new(RuleAction::Read, "/**", Effect::Allow),
    ];
    for mode in [PermissionMode::Ask, PermissionMode::AcceptEdits] {
        let root = Path::new(ROOT);
        let mut s = RuleSet::for_mode(&mode, root);
        s.push_layer(Layer::User, &[], root);
        s.push_layer(Layer::Project, &[], root);
        s.push_layer(Layer::Agent, &named, root);
        for p in [
            "/work/proj/.git/config",
            "/work/proj/.git/hooks/pre-commit",
            "/work/proj/.agentcode/config.toml",
            "/work/proj/.agentcode/agents/reviewer.md",
        ] {
            assert_eq!(edit(&s, p), Effect::Ask, "{mode:?} {p}");
        }
        assert_eq!(read(&s, "/work/proj/.git/config"), Effect::Ask, "{mode:?}");
        // An allow naming the part, in the user's configuration, does.
        for (rule, p) in [
            (&named[3], "/work/proj/.agentcode/config.toml"),
            (&named[0], "/work/proj/.git/config"),
        ] {
            let mut u = RuleSet::for_mode(&mode, root);
            u.push_layer(Layer::User, std::slice::from_ref(rule), root);
            assert_eq!(edit(&u, p), Effect::Allow, "{mode:?} {p}");
        }
    }
    // A project's rules cannot lift it either.
    let root = Path::new(ROOT);
    let mut s = RuleSet::for_mode(&PermissionMode::AcceptEdits, root);
    s.push_layer(Layer::Project, &named, root);
    assert_eq!(edit(&s, "/work/proj/.agentcode/config.toml"), Effect::Ask);
    assert_eq!(edit(&s, "/work/proj/.git/config"), Effect::Ask);
}

#[test]
fn reading_inside_a_git_directory_asks() {
    for mode in [
        PermissionMode::Ask,
        PermissionMode::AcceptEdits,
        PermissionMode::Plan,
    ] {
        let s = set(mode.clone(), &[]);
        assert_eq!(read(&s, "/work/proj/.git/config"), Effect::Ask, "{mode:?}");
        assert_eq!(read(&s, "/work/proj/.Git/config"), Effect::Ask, "{mode:?}");
        assert_eq!(read(&s, "/work/proj/src/a.rs"), Effect::Allow, "{mode:?}");
        assert_eq!(read(&s, "/work/proj/.gitignore"), Effect::Allow, "{mode:?}");
        assert_eq!(read(&s, "/work/proj/AGENTS.md"), Effect::Allow, "{mode:?}");
    }
    let s = set(PermissionMode::FullAccess, &[]);
    assert_eq!(read(&s, "/work/proj/.git/config"), Effect::Allow);
}

#[test]
fn path_denies_ignore_case() {
    let deny = Rule::new(RuleAction::Read, "secrets/**", Effect::Deny);
    let s = set(PermissionMode::Ask, &[(Layer::Project, deny)]);
    for p in [
        "/work/proj/secrets/k",
        "/work/proj/SECRETS/k",
        "/work/proj/Secrets/K",
    ] {
        assert_eq!(read(&s, p), Effect::Deny, "{p}");
    }
    assert_eq!(read(&s, "/work/proj/src/secrets.rs"), Effect::Allow);
    // An allow still matches case exactly.
    let allow = Rule::new(RuleAction::Edit, "src/**", Effect::Allow);
    let s = set(PermissionMode::Ask, &[(Layer::User, allow)]);
    assert_eq!(edit(&s, "/work/proj/src/a.rs"), Effect::Allow);
    assert_eq!(edit(&s, "/work/proj/SRC/a.rs"), Effect::Ask);
}

/// git takes any directory holding `HEAD`, `objects/` and `refs/` for a git
/// directory, so in a workspace that is not a repository an agent could
/// plant one (and its `config` with `core.fsmonitor`) without a `.git`.
#[test]
fn a_directory_shaped_like_a_git_directory_is_protected_too() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    let mut s = RuleSet::for_mode(&PermissionMode::AcceptEdits, &root);
    s.push_layer(Layer::User, &[], &root);
    // Planting the shape: HEAD always asks.
    assert_eq!(edit(&s, &at("HEAD")), Effect::Ask);
    assert_eq!(edit(&s, &at("sub/HEAD")), Effect::Ask);
    // Before HEAD exists, ordinary names are ordinary.
    assert_eq!(edit(&s, &at("config")), Effect::Allow);
    assert_eq!(edit(&s, &at("objects/x")), Effect::Allow);
    // Once the root looks like a git directory, writes inside it ask.
    std::fs::create_dir_all(root.join("objects")).unwrap();
    std::fs::write(root.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    for p in ["config", "hooks/pre-commit", "src/main.rs"] {
        assert_eq!(edit(&s, &at(p)), Effect::Ask, "{p}");
    }
    // Plan mode still refuses; full access still allows; reads are as usual.
    let plan = RuleSet::for_mode(&PermissionMode::Plan, &root);
    assert_eq!(edit(&plan, &at("config")), Effect::Deny);
    let full = RuleSet::for_mode(&PermissionMode::FullAccess, &root);
    assert_eq!(edit(&full, &at("config")), Effect::Allow);
    assert_eq!(read(&s, &at("config")), Effect::Allow);
    // A person's exact answer lifts it.
    let saved = Rule::exact(RuleAction::Edit, &at("config"), Effect::Allow);
    s.push_layer(Layer::Saved, &[saved], &root);
    assert_eq!(edit(&s, &at("config")), Effect::Allow);
}
