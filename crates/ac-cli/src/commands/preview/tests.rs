//! Tests for the trust preview's text.

use super::*;
use ac_protocol::methods::PermissionRuleAction;

fn r(
    action: PermissionRuleAction,
    resource: &str,
    effect: PermissionRuleEffect,
) -> ProjectConfigRule {
    ProjectConfigRule {
        file: ".agentcode/config.toml".into(),
        action,
        resource: resource.into(),
        effect,
    }
}

#[test]
fn allow_rules_come_first_and_are_called_out() {
    let mut out = Vec::new();
    rules(
        &mut out,
        &[
            r(
                PermissionRuleAction::Edit,
                "secrets/**",
                PermissionRuleEffect::Deny,
            ),
            r(
                PermissionRuleAction::Execute,
                "make*",
                PermissionRuleEffect::Allow,
            ),
            r(
                PermissionRuleAction::Fetch,
                "*\x1b[2J",
                PermissionRuleEffect::Ask,
            ),
        ],
    );
    let text = out.join("\n");
    let allow = text.find("ALLOW WITHOUT ASKING (1)").unwrap();
    assert!(allow < text.find("#2 execute make*").unwrap());
    assert!(text.find("#2 execute make*").unwrap() < text.find("deny:").unwrap());
    assert!(text.contains("#1 edit secrets/**"));
    assert!(
        text.contains("the last rule that matches decides"),
        "{text}"
    );
    assert!(!text.contains('\x1b'), "{text}");
    let mut none = Vec::new();
    rules(&mut none, &[]);
    assert!(none.is_empty());
}

fn project_agent(id: &str) -> ProjectConfigAgent {
    ProjectConfigAgent {
        id: id.into(),
        file: format!(".agentcode/agents/{id}.md"),
        driver: Some("mock".into()),
        name: None,
        description: None,
        command: None,
        env: Vec::new(),
        model: None,
        permission_mode: None,
        permission_rules: false,
        rules: Vec::new(),
        rules_incomplete: false,
        mcp: Vec::new(),
        replaces: None,
    }
}

fn agent_rule(id: &str, resource: &str, effect: PermissionRuleEffect) -> ProjectConfigRule {
    ProjectConfigRule {
        file: format!(".agentcode/agents/{id}.md"),
        action: PermissionRuleAction::Execute,
        resource: resource.into(),
        effect,
    }
}

/// An agent's own rules are listed under it, allow first and marked as
/// acting without asking, inert; a default mode of full access or auto
/// is warned about.
#[test]
fn an_agents_own_rules_and_open_mode_are_shown_under_it() {
    let mut a = project_agent("builder");
    a.permission_rules = true;
    a.permission_mode = Some(PermissionMode::FullAccess);
    a.rules = vec![
        agent_rule("builder", "rm*", PermissionRuleEffect::Deny),
        agent_rule("builder", "make\x1b[2J*", PermissionRuleEffect::Allow),
    ];
    let mut out = Vec::new();
    agent(&mut out, &a);
    let text = out.join("\n");
    let allow = text.find("ALLOW WITHOUT ASKING (1)").unwrap();
    let make = text.find("#2 execute make\\u001b[2J*").unwrap();
    let deny = text.find("deny:").unwrap();
    assert!(allow < make && make < deny, "{text}");
    assert!(text.contains("#1 execute rm*"), "{text}");
    assert!(
        text.contains("WARNING: it defaults to full access"),
        "{text}"
    );
    assert!(!text.contains('\x1b'), "{text}");
    assert!(!text.contains("has permission rules"), "{text}");

    let mut auto = project_agent("helper");
    auto.permission_mode = Some(PermissionMode::Auto);
    let mut out = Vec::new();
    agent(&mut out, &auto);
    assert!(out.join("\n").contains("WARNING: it defaults to auto"));
    // A mode this program does not know is not passed over in silence.
    let mut odd = project_agent("odd");
    odd.permission_mode = Some(PermissionMode::Unknown("dontAsk\u{202e}".into()));
    let mut out = Vec::new();
    agent(&mut out, &odd);
    let text = out.join("\n");
    assert!(
        text.contains("WARNING: `dontAsk\\u202e` is a permission mode this program does not know"),
        "{text}"
    );
    let mut plan = project_agent("planner");
    plan.permission_mode = Some(PermissionMode::Plan);
    let mut out = Vec::new();
    agent(&mut out, &plan);
    assert!(!out.join("\n").contains("WARNING"));

    // An older server gives only the flag.
    let mut old = project_agent("old");
    old.permission_rules = true;
    let mut out = Vec::new();
    agent(&mut out, &old);
    assert!(out.join("\n").contains("has permission rules"));
}

/// The summary counts allow rules from the project's table and from its
/// agents, and agents that default to full access or auto.
#[test]
fn the_summary_counts_agents_allow_rules_and_open_modes() {
    let mut a = project_agent("a");
    a.permission_mode = Some(PermissionMode::FullAccess);
    a.rules = vec![
        agent_rule("a", "make*", PermissionRuleEffect::Allow),
        agent_rule("a", "rm*", PermissionRuleEffect::Deny),
        agent_rule("a", "ls*", PermissionRuleEffect::Allow),
    ];
    let mut b = project_agent("b");
    b.permission_mode = Some(PermissionMode::Auto);
    let r = ProjectConfigResult {
        trusted: false,
        files: Vec::new(),
        agents: vec![a, b, project_agent("c")],
        mcp_servers: Vec::new(),
        problems: Vec::new(),
        permission_rules: vec![r(
            PermissionRuleAction::Fetch,
            "https://*",
            PermissionRuleEffect::Allow,
        )],
        digest: None,
    };
    let s = summary(&r);
    assert_eq!(
        s,
        "Summary: 3 agents; 3 allow rules act without asking (1 in the project's own rules, \
         2 in its agents' own rules); 2 agents default to full access or auto and do not \
         ask you."
    );
}

/// One of each reads as a sentence.
#[test]
fn the_summary_agrees_in_number() {
    let mut a = project_agent("a");
    a.permission_mode = Some(PermissionMode::FullAccess);
    a.rules = vec![agent_rule("a", "make*", PermissionRuleEffect::Allow)];
    let r = ProjectConfigResult {
        trusted: false,
        files: Vec::new(),
        agents: vec![a],
        mcp_servers: Vec::new(),
        problems: Vec::new(),
        permission_rules: Vec::new(),
        digest: None,
    };
    assert_eq!(
        summary(&r),
        "Summary: 1 agent; 1 allow rule acts without asking (0 in the project's own rules, \
         1 in its agents' own rules); 1 agent defaults to full access or auto and does not \
         ask you."
    );
}

/// An agent whose rules are not all listed says so under itself and in
/// the summary, as does one with a mode this program does not know:
/// neither may pass for harmless.
#[test]
fn rules_left_out_and_unknown_modes_are_said_and_counted() {
    let mut a = project_agent("a");
    a.permission_rules = true;
    a.rules = vec![agent_rule("a", "rm*", PermissionRuleEffect::Deny)];
    a.rules_incomplete = true;
    let mut out = Vec::new();
    agent(&mut out, &a);
    let text = out.join("\n");
    assert!(
        text.contains("WARNING: NOT ALL OF ITS RULES ARE LISTED: 1 here"),
        "{text}"
    );
    assert!(
        text.contains("Read .agentcode/agents/a.md before trusting"),
        "{text}"
    );

    // Every rule unreadable: no list, and still the warning, not the
    // older-server line.
    let mut none = project_agent("none");
    none.permission_rules = true;
    none.rules_incomplete = true;
    let mut out = Vec::new();
    agent(&mut out, &none);
    let text = out.join("\n");
    assert!(
        text.contains("NOT ALL OF ITS RULES ARE LISTED: 0 here"),
        "{text}"
    );
    assert!(!text.contains("this server does not list"), "{text}");

    // An older server: only the flag.
    let mut old = project_agent("old");
    old.permission_rules = true;
    let mut odd = project_agent("odd");
    odd.permission_mode = Some(PermissionMode::Unknown("dontAsk".into()));
    let r = ProjectConfigResult {
        trusted: false,
        files: Vec::new(),
        agents: vec![a, none, old, odd, project_agent("plain")],
        mcp_servers: Vec::new(),
        problems: Vec::new(),
        permission_rules: Vec::new(),
        digest: None,
    };
    let s = summary(&r);
    assert!(
        s.contains("1 agent has a permission mode this program does not know"),
        "{s}"
    );
    assert!(
        s.contains("3 agents have rules that are NOT all listed above"),
        "{s}"
    );

    // Nothing of the kind: the summary does not mention either.
    let r = ProjectConfigResult {
        agents: vec![project_agent("plain")],
        ..r
    };
    let s = summary(&r);
    assert!(
        !s.contains("does not know") && !s.contains("NOT all listed"),
        "{s}"
    );
}
