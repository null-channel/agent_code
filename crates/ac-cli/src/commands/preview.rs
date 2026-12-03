//! The text of `projects config` and `projects trust`: what a project's own
//! configuration defines, for a person to read before trusting it.
//!
//! Every value that comes from the project's files (ids, names, commands,
//! paths, URLs, messages) is untrusted text. Each is made [`inert`] on one
//! line whatever the output is, so a file cannot write to the terminal's
//! controls or forge a line of this listing (a newline in a name shows as
//! `\n`).

use ac_protocol::methods::{
    McpTransport, ProjectConfigAgent, ProjectConfigMcpServer, ProjectConfigProblem,
    ProjectConfigResult,
};
use ac_protocol::model::{AgentOrigin, Project};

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
    }
    if a.permission_rules {
        out.push("    has permission rules (allow, ask or deny actions)".to_owned());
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
    if !r.problems.is_empty() {
        out.push(String::new());
        out.push("Problems:".to_owned());
        out.extend(r.problems.iter().map(problem));
    }
    out.join("\n")
}
