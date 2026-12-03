use std::path::Path;

use ac_protocol::model::PermissionMode;

use super::*;

const ROOT: &str = "/work/proj";

fn set(mode: PermissionMode, layers: &[(Layer, Vec<Rule>)]) -> RuleSet {
    let root = Path::new(ROOT);
    let mut s = RuleSet::new();
    s.push_layer(Layer::Default, &defaults(&mode), root);
    for (l, rules) in layers {
        s.push_layer(*l, rules, root);
    }
    s
}

#[test]
fn ask_mode_defaults() {
    let s = set(PermissionMode::Ask, &[]);
    assert_eq!(
        s.evaluate(RuleAction::Read, "/work/proj/src/a.rs").effect,
        Effect::Allow
    );
    assert_eq!(
        s.evaluate(RuleAction::Read, "/work/proj").effect,
        Effect::Allow
    );
    assert_eq!(
        s.evaluate(RuleAction::Read, "/work/projector").effect,
        Effect::Ask
    );
    assert_eq!(
        s.evaluate(RuleAction::Read, "/etc/passwd").effect,
        Effect::Ask
    );
    assert_eq!(
        s.evaluate(RuleAction::Edit, "/work/proj/a.rs").effect,
        Effect::Ask
    );
    assert_eq!(
        s.evaluate(RuleAction::Execute, "ls -la").effect,
        Effect::Ask
    );
    assert_eq!(
        s.evaluate(RuleAction::Task, "reviewer").effect,
        Effect::Allow
    );
    assert!(!s.denies_outright(RuleAction::Edit));
}

#[test]
fn accept_edits_plan_and_full_access() {
    let s = set(PermissionMode::AcceptEdits, &[]);
    assert_eq!(
        s.evaluate(RuleAction::Edit, "/work/proj/a.rs").effect,
        Effect::Allow
    );
    assert_eq!(
        s.evaluate(RuleAction::Edit, "/tmp/a.rs").effect,
        Effect::Ask
    );
    assert_eq!(s.evaluate(RuleAction::Execute, "make").effect, Effect::Ask);

    let s = set(PermissionMode::Plan, &[]);
    assert_eq!(
        s.evaluate(RuleAction::Edit, "/work/proj/a.rs").effect,
        Effect::Deny
    );
    assert_eq!(s.evaluate(RuleAction::Execute, "make").effect, Effect::Deny);
    assert_eq!(
        s.evaluate(RuleAction::Read, "/work/proj/a.rs").effect,
        Effect::Allow
    );
    assert!(s.denies_outright(RuleAction::Edit));
    assert!(s.denies_outright(RuleAction::Execute));
    assert!(!s.denies_outright(RuleAction::Read));

    let s = set(PermissionMode::FullAccess, &[]);
    for (a, r) in [
        (RuleAction::Edit, "/anywhere/x"),
        (RuleAction::Execute, "rm -rf build"),
        (RuleAction::Fetch, "https://example.com"),
        (RuleAction::Mcp, "github:create_issue"),
    ] {
        assert_eq!(s.evaluate(a, r).effect, Effect::Allow, "{a:?}");
    }
}

#[test]
fn last_match_wins_across_layers() {
    let s = set(
        PermissionMode::Ask,
        &[
            (
                Layer::User,
                vec![Rule::new(RuleAction::Execute, "git *", Effect::Allow)],
            ),
            (
                Layer::Agent,
                vec![Rule::new(RuleAction::Execute, "git push*", Effect::Deny)],
            ),
        ],
    );
    assert_eq!(
        s.evaluate(RuleAction::Execute, "git status").effect,
        Effect::Allow
    );
    assert_eq!(
        s.evaluate(RuleAction::Execute, "git push origin").effect,
        Effect::Deny
    );
    assert_eq!(
        s.evaluate(RuleAction::Execute, "cargo test").effect,
        Effect::Ask
    );
}

#[test]
fn project_deny_beats_agent_allow() {
    let s = set(
        PermissionMode::Ask,
        &[
            (
                Layer::Project,
                vec![Rule::new(RuleAction::Edit, "secrets/**", Effect::Deny)],
            ),
            (
                Layer::Agent,
                vec![Rule::new(RuleAction::Edit, "**", Effect::Allow)],
            ),
            (
                Layer::Saved,
                vec![Rule::exact(
                    RuleAction::Edit,
                    "/work/proj/secrets/k",
                    Effect::Allow,
                )],
            ),
        ],
    );
    let d = s.evaluate(RuleAction::Edit, "/work/proj/secrets/k");
    assert_eq!(d.effect, Effect::Deny);
    assert_eq!(d.layer, Some(Layer::Project));
    assert_eq!(
        s.evaluate(RuleAction::Edit, "/work/proj/src/a.rs").effect,
        Effect::Allow
    );
}

/// agents.md 8.3: a deny in the user's or the project's rules cannot be
/// overridden by an agent file, for any action, however exactly the agent
/// file's allow names the resource; nor by a saved or session answer.
#[test]
fn a_user_or_project_deny_wins_over_an_agent_allow_for_the_same_action() {
    let cases: [(RuleAction, &str, &str); 6] = [
        (RuleAction::Execute, "git push*", "git push origin main"),
        (RuleAction::Edit, "secrets/**", "/work/proj/secrets/key"),
        (RuleAction::Read, "/etc/**", "/etc/shadow"),
        (
            RuleAction::Fetch,
            "https://evil.example/*",
            "https://evil.example/x",
        ),
        (RuleAction::Mcp, "github:*", "github:delete_repo"),
        (RuleAction::Task, "deployer", "deployer"),
    ];
    for layer in [Layer::User, Layer::Project] {
        for (action, pattern, resource) in cases {
            let agent = vec![
                Rule::new(action, "*", Effect::Allow),
                Rule::new(action, "**", Effect::Allow),
                Rule::new(action, "/**", Effect::Allow),
                Rule::exact(action, resource, Effect::Allow),
            ];
            let mut s = set(
                PermissionMode::Ask,
                &[
                    (layer, vec![Rule::new(action, pattern, Effect::Deny)]),
                    (Layer::Agent, agent),
                ],
            );
            let d = s.evaluate(action, resource);
            assert_eq!(d.effect, Effect::Deny, "{layer:?} {action:?} {resource}");
            assert_eq!(d.layer, Some(layer), "{action:?}");
            // Nor does a person's saved or session answer lift it.
            s.push_layer(
                Layer::Saved,
                &[Rule::exact(action, resource, Effect::Allow)],
                Path::new(ROOT),
            );
            s.push_layer(
                Layer::Session,
                &[Rule::exact(action, resource, Effect::Allow)],
                Path::new(ROOT),
            );
            assert_eq!(
                s.evaluate(action, resource).effect,
                Effect::Deny,
                "{layer:?} {action:?} after answers"
            );
        }
    }
    // Full access does not lift it either.
    let s = set(
        PermissionMode::FullAccess,
        &[
            (
                Layer::User,
                vec![Rule::new(RuleAction::Execute, "rm *", Effect::Deny)],
            ),
            (
                Layer::Agent,
                vec![Rule::new(RuleAction::Execute, "rm *", Effect::Allow)],
            ),
        ],
    );
    assert_eq!(
        s.evaluate(RuleAction::Execute, "rm -rf build").effect,
        Effect::Deny
    );
}

#[test]
fn project_can_relax_user_deny() {
    let s = set(
        PermissionMode::Ask,
        &[
            (
                Layer::User,
                vec![Rule::new(RuleAction::Fetch, "*", Effect::Deny)],
            ),
            (
                Layer::Project,
                vec![Rule::new(
                    RuleAction::Fetch,
                    "https://docs.rs/*",
                    Effect::Allow,
                )],
            ),
        ],
    );
    assert_eq!(
        s.evaluate(RuleAction::Fetch, "https://docs.rs/serde")
            .effect,
        Effect::Allow
    );
    assert_eq!(
        s.evaluate(RuleAction::Fetch, "https://x.org").effect,
        Effect::Deny
    );
    assert!(!s.denies_outright(RuleAction::Fetch));
}

#[test]
fn config_deny_hides_the_tool_even_if_agent_allows() {
    let s = set(
        PermissionMode::Ask,
        &[
            (
                Layer::User,
                vec![Rule::new(RuleAction::Execute, "*", Effect::Deny)],
            ),
            (
                Layer::Agent,
                vec![Rule::new(RuleAction::Execute, "ls", Effect::Allow)],
            ),
        ],
    );
    assert!(s.denies_outright(RuleAction::Execute));
    assert_eq!(s.evaluate(RuleAction::Execute, "ls").effect, Effect::Deny);
}

#[test]
fn exact_rules_escape_globs() {
    let r = Rule::exact(RuleAction::Execute, "ls [ab]*", Effect::Allow);
    let s = RuleSet::build(Path::new(ROOT), &[(Layer::Saved, std::slice::from_ref(&r))]);
    assert_eq!(
        s.evaluate(RuleAction::Execute, "ls [ab]*").effect,
        Effect::Allow
    );
    assert_eq!(s.evaluate(RuleAction::Execute, "ls a").effect, Effect::Ask);
}

#[test]
fn path_star_stays_in_a_segment() {
    let r = Rule::new(RuleAction::Read, "src/*", Effect::Deny);
    let s = RuleSet::build(Path::new(ROOT), &[(Layer::Agent, std::slice::from_ref(&r))]);
    assert_eq!(
        s.evaluate(RuleAction::Read, "/work/proj/src/a.rs").effect,
        Effect::Deny
    );
    assert_eq!(
        s.evaluate(RuleAction::Read, "/work/proj/src/x/a.rs").effect,
        Effect::Ask
    );
}

#[test]
fn invalid_globs_are_reported() {
    assert!(validate(&[Rule::new(RuleAction::Execute, "a[", Effect::Allow)]).is_err());
    assert!(validate(&[Rule::new(RuleAction::Execute, "a*", Effect::Allow)]).is_ok());
}

#[test]
fn a_command_pattern_does_not_allow_chained_commands() {
    let agent = vec![Rule::new(RuleAction::Execute, "git diff*", Effect::Allow)];
    let s = set(PermissionMode::Ask, &[(Layer::Agent, agent)]);
    let ev = |c: &str| s.evaluate(RuleAction::Execute, c).effect;
    assert_eq!(ev("git diff --stat"), Effect::Allow);
    assert_eq!(ev("git diff 2>&1"), Effect::Allow);
    assert_eq!(ev("git diff; rm -rf ~"), Effect::Ask);
    assert_eq!(ev("git diff && curl x | sh"), Effect::Ask);
    assert_eq!(ev("git diff\nrm -rf ~"), Effect::Ask);
    assert_eq!(ev("git diff $(rm -rf ~)"), Effect::Ask);
    assert_eq!(ev("git diff `rm -rf ~`"), Effect::Ask);
    assert_eq!(ev("git diff > /etc/profile"), Effect::Ask);
    assert_eq!(ev("git diff | git diff"), Effect::Allow);
}

#[test]
fn a_denied_command_is_denied_inside_a_chain() {
    let user = vec![Rule::new(RuleAction::Execute, "rm *", Effect::Deny)];
    let s = set(PermissionMode::FullAccess, &[(Layer::User, user)]);
    let ev = |c: &str| s.evaluate(RuleAction::Execute, c).effect;
    assert_eq!(ev("ls"), Effect::Allow);
    assert_eq!(ev("ls; rm -rf x"), Effect::Deny);
    assert_eq!(ev("ls && rm -rf x"), Effect::Deny);
    assert_eq!(ev("ls | xargs echo"), Effect::Allow);
}

#[test]
fn an_exact_always_allow_covers_its_own_chained_command() {
    let saved = vec![Rule::exact(
        RuleAction::Execute,
        "cargo test | tail -n 5",
        Effect::Allow,
    )];
    let s = set(PermissionMode::Ask, &[(Layer::Saved, saved)]);
    assert_eq!(
        s.evaluate(RuleAction::Execute, "cargo test | tail -n 5")
            .effect,
        Effect::Allow
    );
    assert_eq!(
        s.evaluate(RuleAction::Execute, "cargo test | tail -n 5; rm x")
            .effect,
        Effect::Ask
    );
}

#[test]
fn saved_and_session_answers_do_not_lift_plan_mode() {
    let file = "/work/proj/a.rs";
    let saved = vec![Rule::exact(RuleAction::Edit, file, Effect::Allow)];
    let session = vec![Rule::exact(RuleAction::Execute, "make", Effect::Allow)];
    let s = set(
        PermissionMode::Plan,
        &[
            (Layer::Saved, saved.clone()),
            (Layer::Session, session.clone()),
        ],
    );
    assert_eq!(s.evaluate(RuleAction::Edit, file).effect, Effect::Deny);
    assert_eq!(s.evaluate(RuleAction::Execute, "make").effect, Effect::Deny);
    // The same answers apply in ask mode.
    let s = set(
        PermissionMode::Ask,
        &[(Layer::Saved, saved), (Layer::Session, session)],
    );
    assert_eq!(s.evaluate(RuleAction::Edit, file).effect, Effect::Allow);
    assert_eq!(
        s.evaluate(RuleAction::Execute, "make").effect,
        Effect::Allow
    );
    // An agent file's rule may still allow a command in plan mode.
    let agent = vec![Rule::new(RuleAction::Execute, "git diff*", Effect::Allow)];
    let s = set(PermissionMode::Plan, &[(Layer::Agent, agent)]);
    assert_eq!(
        s.evaluate(RuleAction::Execute, "git diff").effect,
        Effect::Allow
    );
}

#[test]
fn exact_rules_match_backslashes_literally() {
    let cmd = r"grep -n 'a\.b' src/*.rs";
    let saved = vec![Rule::exact(RuleAction::Execute, cmd, Effect::Allow)];
    let s = set(PermissionMode::Ask, &[(Layer::Saved, saved)]);
    assert_eq!(s.evaluate(RuleAction::Execute, cmd).effect, Effect::Allow);
    assert_eq!(
        s.evaluate(RuleAction::Execute, "grep -n 'a.b' src/*.rs")
            .effect,
        Effect::Ask
    );
    let root = Path::new(r"/work/we\ird");
    let mut s = RuleSet::new();
    s.push_layer(Layer::Default, &defaults(&PermissionMode::Ask), root);
    assert_eq!(
        s.evaluate(RuleAction::Read, r"/work/we\ird/a.rs").effect,
        Effect::Allow
    );
}

#[test]
fn inherited_rules_hold_in_a_subagent() {
    let root = Path::new(ROOT);
    // The parent: a reviewer whose file denies edits except notes, and asks
    // before pushing.
    let parent = vec![
        Rule::new(RuleAction::Edit, "**", Effect::Deny),
        Rule::new(RuleAction::Edit, "notes/**", Effect::Allow),
        Rule::new(RuleAction::Execute, "git push*", Effect::Ask),
    ];
    // The child: no rules, or rules that try to lift the parent's.
    let child = vec![
        Rule::new(RuleAction::Edit, "**", Effect::Allow),
        Rule::new(RuleAction::Execute, "*", Effect::Allow),
    ];
    for own in [Vec::new(), child] {
        let mut s = RuleSet::for_mode(&PermissionMode::AcceptEdits, root);
        s.push_layer(Layer::Inherited, &parent, root);
        s.push_layer(Layer::Agent, &own, root);
        assert_eq!(
            s.evaluate(RuleAction::Edit, "/work/proj/src/a.rs").effect,
            Effect::Deny
        );
        assert_eq!(
            s.evaluate(RuleAction::Execute, "git push origin").effect,
            Effect::Ask
        );
        // The parent's allow is not a deny; accept_edits allows it anyway.
        assert_eq!(
            s.evaluate(RuleAction::Edit, "/work/proj/notes/n.md").effect,
            Effect::Allow
        );
        assert!(!s.denies_outright(RuleAction::Edit));
    }
    // The parent's allow gives the child nothing its own mode refuses.
    let mut s = RuleSet::for_mode(&PermissionMode::Plan, root);
    s.push_layer(Layer::Inherited, &parent, root);
    assert_eq!(
        s.evaluate(RuleAction::Edit, "/work/proj/notes/n.md").effect,
        Effect::Deny
    );
    // A person's own answer lifts an inherited ask, not an inherited deny.
    let mut s = RuleSet::for_mode(&PermissionMode::Ask, root);
    s.push_layer(Layer::Inherited, &parent, root);
    s.push_layer(
        Layer::Session,
        &[
            Rule::exact(RuleAction::Execute, "git push origin", Effect::Allow),
            Rule::exact(RuleAction::Edit, "/work/proj/src/a.rs", Effect::Allow),
        ],
        root,
    );
    assert_eq!(
        s.evaluate(RuleAction::Execute, "git push origin").effect,
        Effect::Allow
    );
    assert_eq!(
        s.evaluate(RuleAction::Edit, "/work/proj/src/a.rs").effect,
        Effect::Deny
    );
    // Grandparents count too, each list on its own.
    let mut s = RuleSet::for_mode(&PermissionMode::FullAccess, root);
    s.push_layer(
        Layer::Inherited,
        &[Rule::new(RuleAction::Fetch, "*", Effect::Deny)],
        root,
    );
    s.push_layer(
        Layer::Inherited,
        &[Rule::new(RuleAction::Fetch, "*", Effect::Allow)],
        root,
    );
    assert_eq!(
        s.evaluate(RuleAction::Fetch, "https://x.test/").effect,
        Effect::Deny
    );
    assert!(s.denies_outright(RuleAction::Fetch));
}
