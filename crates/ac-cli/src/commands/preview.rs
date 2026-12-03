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
    } else if a.permission_rules && !a.rules_incomplete {
        // An older server says only that there are rules.
        out.push(
            "    has permission rules (allow, ask or deny actions); this server does not list \
             them: read its file"
                .to_owned(),
        );
    }
    if a.rules_incomplete {
        out.push(format!(
            "    WARNING: NOT ALL OF ITS RULES ARE LISTED: {} here, and more that cannot be read \
             (see Problems). The numbers count only the listed rules. Read {} before trusting.",
            a.rules.len(),
            u(&a.file)
        ));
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

/// True when an agent has rules of its own that the preview cannot show in
/// full: the server left some out, or (an older server) lists none.
fn unlisted(a: &ProjectConfigAgent) -> bool {
    a.rules_incomplete || (a.permission_rules && a.rules.is_empty())
}

/// The counts the trust command prints before asking, as one line: the
/// allow rules (the project's own and its agents'), which act without
/// asking, and the agents that default to a mode that does not ask. Agents
/// whose mode this program does not know, and agents with rules that are
/// not all listed, are counted too when there are any: neither may pass for
/// harmless.
pub fn summary(r: &ProjectConfigResult) -> String {
    let allows = |rules: &[ProjectConfigRule]| {
        rules
            .iter()
            .filter(|x| x.effect == PermissionRuleEffect::Allow)
            .count()
    };
    let own = allows(&r.permission_rules);
    let agents: usize = r.agents.iter().map(|a| allows(&a.rules)).sum();
    let count = |f: &dyn Fn(&ProjectConfigAgent) -> bool| r.agents.iter().filter(|a| f(a)).count();
    let open = count(&|a| removes_asking(a.permission_mode.as_ref()));
    let odd = count(&|a| a.permission_mode.as_ref().is_some_and(|m| !m.is_known()));
    let hidden = count(&unlisted);
    let n = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut out = format!(
        "Summary: {}; {} without asking ({own} in the project's own rules, {agents} in its \
         agents' own rules); {} to full access or auto and {} not ask you.",
        n(r.agents.len(), "agent", "agents"),
        n(own + agents, "allow rule acts", "allow rules act"),
        n(open, "agent defaults", "agents default"),
        if open == 1 { "does" } else { "do" },
    );
    if odd > 0 {
        out.push_str(&format!(
            " {} a permission mode this program does not know, which may act without asking.",
            n(odd, "agent has", "agents have"),
        ));
    }
    if hidden > 0 {
        out.push_str(&format!(
            " {} rules that are NOT all listed above: read the files named.",
            n(hidden, "agent has", "agents have"),
        ));
    }
    out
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
mod tests;
