//! `sessions`, `agents`, `projects`.

use ac_protocol::ProjectId;
use ac_protocol::methods::{
    AgentList, AgentListParams, AgentProbe, AgentProbeParams, ProjectList, ProjectListParams,
    SessionList, SessionListParams,
};
use ac_protocol::model::{AgentInfo, Availability};

use super::Ctx;
use crate::cli::{AgentsArgs, SessionsArgs};
use crate::error::{CliError, CliResult};
use crate::output::{Table, print_json, shorten};

/// `agentcode sessions`.
pub async fn sessions(ctx: &Ctx, args: SessionsArgs) -> CliResult {
    let project_id = args
        .project
        .as_deref()
        .map(ProjectId::parse)
        .transpose()
        .map_err(|e| CliError::new(format!("--project: {e}")))?;
    let client = ctx.client().await?;
    let mut items = Vec::new();
    let mut cursor = None;
    loop {
        let page = client
            .call::<SessionList>(SessionListParams {
                cursor: cursor.take(),
                limit: args.limit.map(|l| l.min(200)).or(Some(100)),
                project_id: project_id.clone(),
                status: None,
                include_archived: args.all,
            })
            .await?;
        items.extend(page.items);
        cursor = page.next_cursor;
        let full = args.limit.is_some_and(|l| items.len() >= l as usize);
        if cursor.is_none() || full {
            break;
        }
    }
    if let Some(l) = args.limit {
        items.truncate(l as usize);
    }
    if ctx.json() {
        return print_json(&items);
    }
    let mut t = Table::new(["ID", "AGENT", "STATUS", "UPDATED", "TITLE"]);
    for s in &items {
        let mut status = s.status.as_str().to_owned();
        if s.archived {
            status.push_str(" (archived)");
        }
        t.row([
            s.id.to_string(),
            s.agent_id.to_string(),
            status,
            s.updated_at.to_string(),
            shorten(s.title.as_deref().unwrap_or("-"), 60),
        ]);
    }
    t.print_or("No sessions.")
}

fn availability(a: &AgentInfo) -> String {
    let base = match &a.availability {
        Availability::Available => "available".to_owned(),
        Availability::NotInstalled => "not installed".to_owned(),
        Availability::Unauthenticated => "not signed in".to_owned(),
        Availability::Error => "error".to_owned(),
        Availability::NotProbed => "not checked".to_owned(),
        Availability::Unknown(s) => s.clone(),
    };
    match a.probe.as_ref().and_then(|p| p.message.as_deref()) {
        Some(m) if !matches!(a.availability, Availability::Available) => {
            format!("{base}: {}", shorten(m, 60))
        }
        _ => base,
    }
}

/// The agent list, probing each agent first when asked.
pub async fn agent_list(client: &ac_client::Client, probe: bool) -> CliResult<Vec<AgentInfo>> {
    let mut agents = client.call::<AgentList>(AgentListParams {}).await?.agents;
    if probe {
        for a in &mut agents {
            let r = client
                .call::<AgentProbe>(AgentProbeParams {
                    agent_id: a.id.clone(),
                })
                .await?;
            *a = r.agent;
        }
    }
    Ok(agents)
}

/// `agentcode agents`.
pub async fn agents(ctx: &Ctx, args: AgentsArgs) -> CliResult {
    let client = ctx.client().await?;
    let agents = agent_list(&client, args.probe).await?;
    if ctx.json() {
        return print_json(&agents);
    }
    let mut t = Table::new(["ID", "NAME", "DRIVER", "STATE", "NOTES"]);
    for a in &agents {
        let notes = match a.permission_rules_enforced {
            Some(false) => "permission rules not enforced by this driver",
            _ => "",
        };
        t.row([
            a.id.to_string(),
            a.name.clone(),
            a.driver.to_string(),
            availability(a),
            notes.to_owned(),
        ]);
    }
    t.print_or("No agents.")
}

/// `agentcode projects`.
pub async fn projects(ctx: &Ctx) -> CliResult {
    let client = ctx.client().await?;
    let projects = client
        .call::<ProjectList>(ProjectListParams {})
        .await?
        .projects;
    if ctx.json() {
        return print_json(&projects);
    }
    let mut t = Table::new(["ID", "NAME", "GIT", "ROOT"]);
    for p in &projects {
        t.row([
            p.id.to_string(),
            p.name.clone(),
            if p.git { "yes" } else { "no" }.to_owned(),
            p.root.clone(),
        ]);
    }
    t.print_or("No projects.")
}
