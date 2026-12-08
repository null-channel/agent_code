//! `sessions` and `agents` (`projects` is in [`super::projects`]).

use std::collections::HashMap;
use std::time::Duration;

use ac_protocol::methods::{
    AgentList, AgentListParams, AgentProbe, AgentProbeParams, ServerInfo, ServerInfoParams,
    SessionList, SessionListParams,
};
use ac_protocol::model::{AgentInfo, AgentOrigin, Availability};
use ac_protocol::{MachineId, ProjectId, Timestamp};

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
    // Which computer, only when some session is on another one. A
    // session's computer is its project's.
    let (where_, names) = session_computers(&client).await?;
    let elsewhere = items
        .iter()
        .any(|s| where_.get(&s.project_id).is_some_and(Option::is_some));
    let mut header = vec!["ID", "AGENT"];
    if elsewhere {
        header.push("COMPUTER");
    }
    header.extend(["STATUS", "UPDATED", "TITLE"]);
    let mut t = Table::new(header);
    for s in &items {
        let mut status = s.status.as_str().to_owned();
        if s.archived {
            status.push_str(" (archived)");
        }
        let mut row = vec![s.id.to_string(), s.agent_id.to_string()];
        if elsewhere {
            let machine = where_.get(&s.project_id).and_then(Option::as_ref);
            row.push(computer(&names, machine));
        }
        row.extend([
            status,
            s.updated_at.to_string(),
            shorten(s.title.as_deref().unwrap_or("-"), 60),
        ]);
        t.row(row);
    }
    t.print_or("No sessions.")
}

/// The computer of each project (`None` for this one), and the computers'
/// names; both empty when the server relays no other computer.
async fn session_computers(
    client: &ac_client::Client,
) -> CliResult<(
    HashMap<ProjectId, Option<MachineId>>,
    HashMap<MachineId, String>,
)> {
    if !super::capabilities(client).machines {
        return Ok(Default::default());
    }
    let projects = super::projects::all(client)
        .await?
        .into_iter()
        .map(|p| (p.id, p.machine_id))
        .collect();
    Ok((projects, super::machines::names(client).await?))
}

/// The COMPUTER cell: the computer's name, `here` for this one, the id of one
/// no longer listed.
pub fn computer(names: &HashMap<MachineId, String>, machine: Option<&MachineId>) -> String {
    match machine {
        None => "here".to_owned(),
        Some(id) => names.get(id).cloned().unwrap_or_else(|| id.to_string()),
    }
}

/// An agent's availability in words, the same in `agents` and `doctor`. An
/// agent whose check started its program but got no answer is `failing`
/// (the server reports `error` with the reason), never available.
pub fn availability_state(a: &Availability) -> String {
    match a {
        Availability::Available => "available".to_owned(),
        Availability::NotInstalled => "not installed".to_owned(),
        Availability::Unauthenticated => "not signed in".to_owned(),
        Availability::Error => "failing".to_owned(),
        Availability::NotProbed => "not checked".to_owned(),
        Availability::Unknown(s) => s.clone(),
    }
}

fn availability(a: &AgentInfo) -> String {
    let base = availability_state(&a.availability);
    match a.probe.as_ref().and_then(|p| p.message.as_deref()) {
        // Why it was not checked, and how to make it checkable: in full.
        Some(m) if matches!(a.availability, Availability::NotProbed) => format!("{base}: {m}"),
        Some(m) if !matches!(a.availability, Availability::Available) => {
            format!("{base}: {}", shorten(m, 60))
        }
        _ => base,
    }
}

/// Where an agent comes from, for a table.
pub fn origin(a: &AgentInfo) -> String {
    match &a.origin {
        Some(AgentOrigin::BuiltIn) => "built in".to_owned(),
        Some(AgentOrigin::User) => "your config".to_owned(),
        Some(AgentOrigin::Project) => "project".to_owned(),
        Some(AgentOrigin::Unknown(s)) => s.clone(),
        None => "-".to_owned(),
    }
}

/// The agent list (as `project` sees it, when given), probing each agent
/// first when asked.
pub async fn agent_list(
    client: &ac_client::Client,
    probe: bool,
    project: Option<&ProjectId>,
) -> CliResult<Vec<AgentInfo>> {
    let mut agents = client
        .call::<AgentList>(AgentListParams {
            machine_id: None,
            project_id: project.cloned(),
        })
        .await?
        .agents;
    if probe {
        for a in &mut agents {
            let r = client
                .call::<AgentProbe>(AgentProbeParams {
                    machine_id: None,
                    agent_id: a.id.clone(),
                    project_id: project.cloned(),
                })
                .await?;
            *a = r.agent;
        }
    }
    Ok(agents)
}

/// How long after its start a server is taken to be still running its
/// first probes (a little more than the server's probe timeout).
const FIRST_PROBES: Duration = Duration::from_secs(40);
/// The longest `agents` waits for them.
const FIRST_PROBES_WAIT: Duration = Duration::from_secs(5);
/// How often it looks again meanwhile.
const FIRST_PROBES_POLL: Duration = Duration::from_millis(100);

/// True when an agent has not been checked yet. One the server chose not
/// to check (its report says why, for example a relative command) is not
/// waited for: no probe will change it.
fn unprobed(agents: &[AgentInfo]) -> bool {
    agents
        .iter()
        .any(|a| matches!(a.availability, Availability::NotProbed) && a.probe.is_none())
}

/// The agent list, waiting briefly for the first probes of a server that
/// has just started (one this command may have started itself), so a first
/// run does not show every agent as not checked. A server that has been up
/// for a while and still has unprobed agents runs without start-up probes;
/// nothing is waited for then.
async fn after_first_probes(
    client: &ac_client::Client,
    mut agents: Vec<AgentInfo>,
    project: Option<&ProjectId>,
) -> CliResult<Vec<AgentInfo>> {
    if !unprobed(&agents) {
        return Ok(agents);
    }
    let info = client.call::<ServerInfo>(ServerInfoParams {}).await?;
    let up_ms = Timestamp::now()
        .unix_millis()
        .saturating_sub(info.started_at.unix_millis());
    if up_ms > FIRST_PROBES.as_millis() as i64 {
        return Ok(agents);
    }
    let deadline = tokio::time::Instant::now() + FIRST_PROBES_WAIT;
    while unprobed(&agents) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(FIRST_PROBES_POLL).await;
        agents = client
            .call::<AgentList>(AgentListParams {
                machine_id: None,
                project_id: project.cloned(),
            })
            .await?
            .agents;
    }
    Ok(agents)
}

/// `agentcode agents`.
pub async fn agents(ctx: &Ctx, args: AgentsArgs) -> CliResult {
    let client = ctx.client().await?;
    let project = match &args.project {
        Some(v) => Some(super::projects::named(&client, v).await?.id),
        None => None,
    };
    let mut agents = agent_list(&client, args.probe, project.as_ref()).await?;
    if !args.probe {
        agents = after_first_probes(&client, agents, project.as_ref()).await?;
    }
    if ctx.json() {
        return print_json(&agents);
    }
    let mut t = Table::new(["ID", "NAME", "DRIVER", "ORIGIN", "STATE", "NOTES"]);
    for a in &agents {
        let notes = match a.permission_rules_enforced {
            Some(false) => "permission rules not enforced by this driver",
            _ => "",
        };
        t.row([
            a.id.to_string(),
            a.name.clone(),
            a.driver.to_string(),
            origin(a),
            availability(a),
            notes.to_owned(),
        ]);
    }
    t.print_or("No agents.")
}
