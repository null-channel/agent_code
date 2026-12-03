//! URL rules (SEC-B-5).

use std::path::Path;

use ac_protocol::model::PermissionMode;

use super::super::{Effect, Layer, Rule, RuleAction, RuleSet};

fn set(mode: PermissionMode, rules: &[(&str, Effect)]) -> RuleSet {
    let root = Path::new("/work/proj");
    let mut s = RuleSet::for_mode(&mode, root);
    let rules: Vec<Rule> = rules
        .iter()
        .map(|(r, e)| Rule::new(RuleAction::Fetch, *r, *e))
        .collect();
    s.push_layer(Layer::User, &rules, root);
    s
}

fn ev(s: &RuleSet, url: &str) -> Effect {
    s.evaluate(RuleAction::Fetch, url).effect
}

#[test]
fn a_host_glob_stays_in_its_host() {
    let s = set(
        PermissionMode::Ask,
        &[("https://*.github.com/*", Effect::Allow)],
    );
    for url in [
        "https://api.github.com/repos",
        "https://raw.github.com/",
        "https://API.GitHub.com/x?q=1",
    ] {
        assert_eq!(ev(&s, url), Effect::Allow, "{url}");
    }
    for url in [
        "https://attacker.example/.github.com/?k=SECRET",
        "https://169.254.169.254/latest/meta-data/iam/security-credentials/x.github.com/",
        "https://github.com.attacker.example/",
        "https://a.b.github.com/",
        "https://github.com/",
        "http://api.github.com/",
        "https://api.github.com:8443/",
        "https://user:pw@api.github.com/",
        "https://api.github.com@attacker.example/",
        "not a url",
    ] {
        assert_eq!(ev(&s, url), Effect::Ask, "{url}");
    }
}

#[test]
fn hosts_paths_and_ports_as_written() {
    let s = set(
        PermissionMode::Ask,
        &[
            ("https://docs.rs/*", Effect::Allow),
            ("https://**.example.org/*", Effect::Allow),
            ("http://localhost:3000/api/*", Effect::Allow),
            ("https://exact.test", Effect::Allow),
        ],
    );
    assert_eq!(ev(&s, "https://docs.rs/serde/latest/serde/"), Effect::Allow);
    assert_eq!(ev(&s, "https://docs.rs/serde?go=1"), Effect::Allow);
    assert_eq!(ev(&s, "https://docs.rs.evil.test/serde"), Effect::Ask);
    assert_eq!(ev(&s, "https://a.b.example.org/x"), Effect::Allow);
    assert_eq!(ev(&s, "https://example.org/x"), Effect::Allow);
    assert_eq!(ev(&s, "https://example.org.evil/x"), Effect::Ask);
    assert_eq!(ev(&s, "http://localhost:3000/api/v1"), Effect::Allow);
    assert_eq!(ev(&s, "http://localhost:3001/api/v1"), Effect::Ask);
    assert_eq!(ev(&s, "https://exact.test"), Effect::Allow);
    assert_eq!(ev(&s, "https://exact.test/other"), Effect::Ask);
}

#[test]
fn denies_match_leniently() {
    let s = set(
        PermissionMode::FullAccess,
        &[
            ("https://evil.test", Effect::Deny),
            ("https://*.corp.test/admin/*", Effect::Deny),
            ("*pastebin*", Effect::Deny),
        ],
    );
    for url in [
        "https://evil.test/",
        "https://evil.test/any/path",
        "https://evil.test:444/",
        "https://me@evil.test/",
        "https://EVIL.test/",
        "https://x.corp.test/ADMIN/users",
        "https://x.corp.test/%61dmin/users",
        "https://pastebin.com/raw/x",
    ] {
        assert_eq!(ev(&s, url), Effect::Deny, "{url}");
    }
    assert_eq!(ev(&s, "https://good.test/"), Effect::Allow);
}

#[test]
fn private_hosts_need_a_rule_naming_them() {
    // No mode and no glob reaches a private host.
    for mode in [PermissionMode::Ask, PermissionMode::FullAccess] {
        let s = set(
            mode,
            &[("*", Effect::Allow), ("https://*/*", Effect::Allow)],
        );
        for url in [
            "http://127.0.0.1:8080/",
            "http://169.254.169.254/latest/meta-data/",
            "http://localhost/",
        ] {
            assert_eq!(s.evaluate_private_fetch(url).effect, Effect::Deny, "{url}");
        }
    }
    let s = set(
        PermissionMode::Ask,
        &[("http://localhost:3000/*", Effect::Allow)],
    );
    assert_eq!(
        s.evaluate_private_fetch("http://localhost:3000/x").effect,
        Effect::Allow
    );
    assert_eq!(
        s.evaluate_private_fetch("http://localhost:3001/x").effect,
        Effect::Deny
    );
}
