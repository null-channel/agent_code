//! The text of `projects config` and `projects trust`: what a project's own
//! configuration defines, for a person to read before trusting it.
//!
//! Every value that comes from the project's files (ids, names, commands,
//! paths, URLs, messages) is untrusted text. Each is made [`inert`] on one
//! line whatever the output is, so a file cannot write to the terminal's
//! controls or forge a line of this listing (a newline in a name shows as
//! `\n`).

use ac_protocol::methods::{
    McpTransport, PermissionRuleEffect, ProjectConfigAgent, ProjectConfigMcpServer,
    ProjectConfigProblem, ProjectConfigResult, ProjectConfigRule,
};
use ac_protocol::model::{AgentOrigin, PermissionMode, Project};

use crate::output::{Lines, inert};

/// One untrusted value, inert and on one line.
fn u(text: &str) -> String {
    inert(text, Lines::Escape).into_owned()
}

/// A command line, each argument inert, separated by spaces.
fn command(args: &[String]) -> String {
    args.iter().map(|a| u(a)).collect::<Vec<_>>().join(" ")
}

fn list(names: &[String]) -> String {
    names.iter().map(|n| u(n)).collect::<Vec<_>>().join(", ")
}

/// Where a replaced agent comes from, as a phrase.
fn origin(o: &AgentOrigin) -> String {
    match o {
        AgentOrigin::BuiltIn => "the built-in agent".to_owned(),
        AgentOrigin::User => "your own agent (your configuration)".to_owned(),
        AgentOrigin::Project => "a project agent".to_owned(),
        AgentOrigin::Unknown(s) => format!("an agent ({})", u(s)),
    }
}

fn agent(out: &mut Vec<String>, a: &ProjectConfigAgent) {
    out.push(format!("  {}  ({})", u(a.id.as_str()), u(&a.file)));
    let driver = match &a.driver {
        Some(d) => u(d.as_str()),
        None => "the driver of the agent it replaces".to_owned(),
    };
    out.push(format!("    driver: {driver}"));
    if let Some(n) = &a.name {
        out.push(format!("    name: {}", u(n)));
    }
    if let Some(d) = &a.description {
        out.push(format!("    description: {}", u(d)));
    }
    match &a.command {
        Some(c) => out.push(format!("    runs: {}", command(c))),
        None => out.push("    runs: the driver's own program".to_owned()),
    }
    if !a.env.is_empty() {
        out.push(format!("    sets environment variables: {}", list(&a.env)));
    }
    if let Some(m) = &a.model {
        out.push(format!("    model: {}", u(m)));
    }
    if let Some(m) = &a.permission_mode {
        out.push(format!("    permission mode: {}", u(m.as_str())));
        if let Some(w) = mode_warning(m) {
            out.push(format!("    WARNING: {w}"));
        } else if !m.is_known() {
            out.push(format!(
                "    WARNING: `{}` is a permission mode this program does not know: what it \
                 lets the agent do without asking is up to its driver",
                u(m.as_str())
            ));
        }
    }
    if !a.rules.is_empty() {
        out.push(
            "    its own permission rules (numbered in its order, the last rule that matches \
             decides):"
                .to_owned(),
        );
        rule_groups(out, &a.rules, "      ", "this agent may do these");
    } else if a.permission_rules {
        // An older server says only that there are rules.
        out.push(
            "    has permission rules (allow, ask or deny actions); this server does not list \
             them: read its file"
                .to_owned(),
        );
    }
    if !a.mcp.is_empty() {
        out.push(format!("    MCP servers: {}", list(&a.mcp)));
    }
    if let Some(r) = &a.replaces {
        out.push(format!(
            "    replaces {} `{}` in this project",
            origin(r),
            u(a.id.as_str())
        ));
    }
}

fn transport(t: &McpTransport) -> String {
    match t {
        McpTransport::Stdio => "stdio".to_owned(),
        McpTransport::Http => "http".to_owned(),
        McpTransport::Sse => "sse".to_owned(),
        McpTransport::Unknown(s) => u(s),
    }
}

fn mcp(out: &mut Vec<String>, s: &ProjectConfigMcpServer) {
    out.push(format!(
        "  {}  ({}, {})",
        u(&s.name),
        transport(&s.transport),
        u(&s.file)
    ));
    if let Some(c) = &s.command {
        out.push(format!("    runs: {}", command(c)));
    }
    if let Some(d) = &s.cwd {
        out.push(format!("    in: {}", u(d)));
    }
    if let Some(url) = &s.url {
        out.push(format!("    connects to: {}", u(url)));
    }
    if !s.env.is_empty() {
        out.push(format!("    sets environment variables: {}", list(&s.env)));
    }
    if !s.headers.is_empty() {
        out.push(format!("    sends headers: {}", list(&s.headers)));
    }
    if s.replaces {
        out.push(format!(
            "    replaces your own MCP server `{}` in this project",
            u(&s.name)
        ));
    }
}

fn problem(p: &ProjectConfigProblem) -> String {
    let mut at = Vec::new();
    if let Some(f) = &p.file {
        at.push(u(f));
    }
    if let Some(k) = &p.key {
        at.push(format!("`{}`", u(k)));
    }
    if at.is_empty() {
        format!("  {}", u(&p.message))
    } else {
        format!("  {}: {}", at.join(" "), u(&p.message))
    }
}

/// The preview as lines of text, without a trailing newline.
pub fn render(project: &Project, r: &ProjectConfigResult) -> String {
    let mut out = vec![
        format!("Project {} ({})", u(&project.name), u(&project.root)),
        format!(
            "Trusted: {}",
            if r.trusted {
                "yes: its own configuration is loaded"
            } else {
                "no: its own configuration is ignored"
            }
        ),
    ];
    if r.files.is_empty() && r.problems.is_empty() {
        out.push(String::new());
        out.push("It has no configuration of its own (no .agentcode/config.toml or .agentcode/agents/*.md).".to_owned());
        return out.join("\n");
    }
    out.push(String::new());
    out.push("Files:".to_owned());
    for f in &r.files {
        match &f.problem {
            None => out.push(format!("  {}", u(&f.path))),
            Some(p) => out.push(format!("  {}  (not loaded: {})", u(&f.path), u(p))),
        }
    }
    out.push(String::new());
    if r.agents.is_empty() {
        out.push("Agents: none".to_owned());
    } else {
        out.push("Agents:".to_owned());
        for a in &r.agents {
            agent(&mut out, a);
        }
    }
    out.push(String::new());
    if r.mcp_servers.is_empty() {
        out.push("MCP servers: none".to_owned());
    } else {
        out.push("MCP servers:".to_owned());
        for s in &r.mcp_servers {
            mcp(&mut out, s);
        }
    }
    rules(&mut out, &r.permission_rules);
    if !r.problems.is_empty() {
        out.push(String::new());
        out.push("Problems:".to_owned());
        out.extend(r.problems.iter().map(problem));
    }
    out.join("\n")
}

/// What a default permission mode removes, when it removes asking: full
/// access never asks, and auto leaves every decision to the agent's own
/// harness.
fn mode_warning(m: &PermissionMode) -> Option<&'static str> {
    match m {
        PermissionMode::FullAccess => {
            Some("it defaults to full access: it acts without asking you, whatever the rules say")
        }
        PermissionMode::Auto => {
            Some("it defaults to auto: its own harness decides what it does without asking you")
        }
        _ => None,
    }
}

/// True for a mode [`mode_warning`] warns about.
fn removes_asking(m: Option<&PermissionMode>) -> bool {
    m.is_some_and(|m| mode_warning(m).is_some())
}

/// The counts the trust command prints before asking, as one line: the
/// allow rules (the project's own and its agents'), which act without
/// asking, and the agents that default to a mode that does not ask.
pub fn summary(r: &ProjectConfigResult) -> String {
    let allows = |rules: &[ProjectConfigRule]| {
        rules
            .iter()
            .filter(|x| x.effect == PermissionRuleEffect::Allow)
            .count()
    };
    let own = allows(&r.permission_rules);
    let agents: usize = r.agents.iter().map(|a| allows(&a.rules)).sum();
    let open = r
        .agents
        .iter()
        .filter(|a| removes_asking(a.permission_mode.as_ref()))
        .count();
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    format!(
        "Summary: {} {} that act without asking ({own} in the project's own rules, {agents} in \
         its agents' own rules); {} {} to full access or auto, which act without asking you.",
        plural(r.agents.len(), "agent,", "agents,"),
        plural(own + agents, "allow rule", "allow rules"),
        plural(open, "agent", "agents"),
        if open == 1 { "defaults" } else { "default" },
    )
}

/// One rule, with its place in its list: within a list the last rule that
/// matches an action decides, so a later allow undoes an earlier deny.
fn rule_line(indent: &str, n: usize, r: &ProjectConfigRule) -> String {
    format!(
        "{indent}#{n} {} {}  ({})",
        u(r.action.as_str()),
        u(&r.resource),
        u(&r.file)
    )
}

/// The project's permission rules: those that allow first, called out,
/// since they let an agent act without asking; then those that ask or
/// deny. Each carries its number in the file, since the last rule that
/// matches decides.
fn rules(out: &mut Vec<String>, rules: &[ProjectConfigRule]) {
    if rules.is_empty() {
        return;
    }
    out.push(String::new());
    out.push(
        "Permission rules (for every session in this project; numbered in file order, the last \
         rule that matches decides):"
            .to_owned(),
    );
    rule_groups(out, rules, "  ", "agents may do these");
}

/// `rules` grouped, allow first: under a heading that says they act
/// without asking (`who` may do these), then ask, deny and any other
/// effect. Headings at `indent`, rules two spaces further in.
fn rule_groups(out: &mut Vec<String>, rules: &[ProjectConfigRule], indent: &str, who: &str) {
    let inner = format!("{indent}  ");
    let rule_line = |n: usize, r: &ProjectConfigRule| rule_line(&inner, n, r);
    let numbered: Vec<(usize, &ProjectConfigRule)> =
        rules.iter().enumerate().map(|(i, r)| (i + 1, r)).collect();
    let of = |effect: &PermissionRuleEffect| -> Vec<(usize, &ProjectConfigRule)> {
        numbered
            .iter()
            .filter(|(_, r)| r.effect == *effect)
            .copied()
            .collect()
    };
    let allows = of(&PermissionRuleEffect::Allow);
    if !allows.is_empty() {
        out.push(format!(
            "{indent}ALLOW WITHOUT ASKING ({}): {who} without asking you",
            allows.len()
        ));
        out.extend(allows.iter().map(|(n, r)| rule_line(*n, r)));
    }
    for (label, effect) in [
        ("ask first", PermissionRuleEffect::Ask),
        ("deny", PermissionRuleEffect::Deny),
    ] {
        let these = of(&effect);
        if !these.is_empty() {
            out.push(format!("{indent}{label}:"));
            out.extend(these.iter().map(|(n, r)| rule_line(*n, r)));
        }
    }
    let other: Vec<&(usize, &ProjectConfigRule)> = numbered
        .iter()
        .filter(|(_, r)| !r.effect.is_known())
        .collect();
    if !other.is_empty() {
        out.push(format!("{indent}other:"));
        out.extend(
            other
                .iter()
                .map(|(n, r)| format!("{} -> {}", rule_line(*n, r), u(r.effect.as_str()))),
        );
    }
}

#[cfg(test)]
mod tests {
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
            text.contains(
                "WARNING: `dontAsk\\u202e` is a permission mode this program does not know"
            ),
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
        assert!(s.contains("3 agents"), "{s}");
        assert!(s.contains("3 allow rules that act without asking"), "{s}");
        assert!(s.contains("1 in the project's own rules"), "{s}");
        assert!(s.contains("2 in its agents' own rules"), "{s}");
        assert!(s.contains("2 agents default to full access or auto"), "{s}");
    }
}
