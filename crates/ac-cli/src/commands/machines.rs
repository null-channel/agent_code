//! `agentcode machines`: the other computers the server reaches over SSH
//! (`machine/*`), and naming a computer anywhere a command takes one.
//!
//! - `machines` lists them: name, host, whether each is connected, and why
//!   not when it is not.
//! - `machines add HOST [--name NAME] [--command PATH]` adds one and waits a
//!   little for the first connection, to say how it went.
//! - `machines remove COMPUTER` and `machines connect COMPUTER` (try again
//!   now) take a name or an id.
//!
//! A computer is named by its id or its name; an unknown or ambiguous name
//! is an error that lists the names. Against a server that does not relay
//! other computers each of these says so and does nothing.

use std::collections::HashMap;
use std::time::Duration;

use ac_client::Client;
use ac_protocol::MachineId;
use ac_protocol::methods::{
    MachineAdd, MachineAddParams, MachineConnect, MachineConnectParams, MachineList,
    MachineListParams, MachineRemove, MachineRemoveParams,
};
use ac_protocol::model::{Machine, MachineStatus, SshTarget};
use serde_json::json;

use super::{Ctx, capabilities, server_name};
use crate::cli::{MachinesArgs, MachinesCommand};
use crate::error::{CliError, CliResult};
use crate::output::{Table, print_json, println_out};

/// How long `add` and `connect` wait for the first answer from the
/// computer before saying it is still connecting.
const SETTLE: Duration = Duration::from_secs(15);
/// How often they look meanwhile.
const SETTLE_POLL: Duration = Duration::from_millis(200);

/// `agentcode machines ...`.
pub async fn machines(ctx: &Ctx, args: MachinesArgs) -> CliResult {
    let client = ctx.client().await?;
    require(&client)?;
    match args.command {
        None => list(ctx, &client).await,
        Some(MachinesCommand::Add {
            host,
            name,
            command,
        }) => add(ctx, &client, host, name, command).await,
        Some(MachinesCommand::Remove { computer }) => remove(ctx, &client, &computer).await,
        Some(MachinesCommand::Connect { computer }) => connect(ctx, &client, &computer).await,
    }
}

/// Fails unless the server relays other computers.
pub fn require(client: &Client) -> CliResult {
    if capabilities(client).machines {
        Ok(())
    } else {
        Err(CliError::new(
            "this server cannot reach other computers (its agentcode is older than this program)",
        ))
    }
}

/// The computers, in the order they were added.
pub async fn all(client: &Client) -> CliResult<Vec<Machine>> {
    Ok(client
        .call::<MachineList>(MachineListParams {})
        .await?
        .machines)
}

/// The names of the computers by id; empty when the server relays none
/// (or cannot).
pub async fn names(client: &Client) -> CliResult<HashMap<MachineId, String>> {
    if !capabilities(client).machines {
        return Ok(HashMap::new());
    }
    Ok(all(client)
        .await?
        .into_iter()
        .map(|m| (m.id, m.name))
        .collect())
}

/// The computer `value` names: its id, else its name.
pub fn find<'a>(machines: &'a [Machine], value: &str) -> CliResult<&'a Machine> {
    if let Some(m) = machines.iter().find(|m| m.id.as_str() == value) {
        return Ok(m);
    }
    let named: Vec<&Machine> = machines.iter().filter(|m| m.name == value).collect();
    match named.as_slice() {
        [one] => Ok(one),
        [] if machines.is_empty() => Err(CliError::new(format!(
            "no computer `{value}`: none has been added; `agentcode machines add HOST` adds one"
        ))),
        [] => Err(CliError::new(format!(
            "no computer `{value}`; the computers are: {}",
            listed(machines)
        ))),
        many => Err(CliError::new(format!(
            "`{value}` names more than one computer; give its id: {}",
            many.iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn listed(machines: &[Machine]) -> String {
    machines
        .iter()
        .map(|m| m.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where `--on VALUE` points: another computer, or `None` for the
/// server's own (named by the name it gives itself, when no other computer
/// has that name).
pub async fn place(client: &Client, value: &str) -> CliResult<Option<Machine>> {
    require(client)?;
    let machines = all(client).await?;
    let own = server_name(client).is_some_and(|n| n == value);
    if own
        && !machines
            .iter()
            .any(|m| m.name == value || m.id.as_str() == value)
    {
        return Ok(None);
    }
    find(&machines, value).cloned().map(Some)
}

/// Whether a computer is connected, in words.
pub fn status_text(status: &MachineStatus) -> String {
    match status {
        MachineStatus::Connected => "connected".to_owned(),
        MachineStatus::Connecting => "connecting".to_owned(),
        MachineStatus::Disconnected => "not connected".to_owned(),
        MachineStatus::Unknown(s) => s.clone(),
    }
}

/// "NAME is not connected", with why when the server knows.
pub fn not_connected(m: &Machine) -> CliError {
    let mut e = CliError::unavailable(m.id.as_str());
    e.message = match &m.detail {
        Some(d) => format!("{} is not connected: {d}", m.name),
        None => format!("{} is not connected", m.name),
    };
    e
}

/// Fails unless `m` is connected.
pub fn connected(m: &Machine) -> CliResult {
    if m.status == MachineStatus::Connected {
        Ok(())
    } else {
        Err(not_connected(m))
    }
}

/// An `unavailable` error with the computer's name (and why it is not
/// connected) in place of its id, when the server can still be asked.
pub async fn name_unavailable(ctx: &Ctx, e: CliError) -> CliError {
    let Some(id) = e.machine.clone() else {
        return e;
    };
    let look = async {
        let client = ctx.client().await.ok()?;
        all(&client).await.ok()
    };
    match tokio::time::timeout(Duration::from_secs(5), look).await {
        Ok(Some(machines)) => match machines.iter().find(|m| m.id.as_str() == id) {
            Some(m) => not_connected(m),
            None => e,
        },
        _ => e,
    }
}

fn host(m: &Machine) -> String {
    match &m.target.ssh {
        Some(SshTarget {
            host,
            command: Some(c),
        }) => format!("{host} ({c})"),
        Some(SshTarget {
            host,
            command: None,
        }) => host.clone(),
        None => "-".to_owned(),
    }
}

async fn list(ctx: &Ctx, client: &Client) -> CliResult {
    let machines = all(client).await?;
    if ctx.json() {
        return print_json(&machines);
    }
    let mut t = Table::new(["ID", "NAME", "HOST", "STATUS", "DETAIL"]);
    for m in &machines {
        let detail = match m.status {
            MachineStatus::Connected => String::new(),
            _ => m.detail.clone().unwrap_or_default(),
        };
        t.row([
            m.id.to_string(),
            m.name.clone(),
            host(m),
            status_text(&m.status),
            detail,
        ]);
    }
    t.print_or("No other computers. `agentcode machines add HOST` adds one.")
}

/// The computer once it is no longer `connecting`, or as it is when
/// [`SETTLE`] has passed.
async fn settled(client: &Client, m: Machine) -> CliResult<Machine> {
    let deadline = tokio::time::Instant::now() + SETTLE;
    let mut m = m;
    while m.status == MachineStatus::Connecting && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(SETTLE_POLL).await;
        match all(client).await?.into_iter().find(|x| x.id == m.id) {
            Some(now) => m = now,
            None => break,
        }
    }
    Ok(m)
}

/// One sentence on how a computer stands after `add` or `connect`.
fn how_it_went(m: &Machine) -> String {
    match &m.status {
        MachineStatus::Connected => format!("{} is connected.", m.name),
        MachineStatus::Connecting => format!(
            "{} is still connecting; `agentcode machines` shows when it is connected.",
            m.name
        ),
        _ => format!(
            "{} is not connected: {}",
            m.name,
            m.detail.as_deref().unwrap_or("no reason given")
        ),
    }
}

async fn add(
    ctx: &Ctx,
    client: &Client,
    host: String,
    name: Option<String>,
    command: Option<String>,
) -> CliResult {
    let m = client
        .call::<MachineAdd>(MachineAddParams {
            name,
            ssh: SshTarget { host, command },
            idempotency_key: None,
        })
        .await?
        .machine;
    let m = settled(client, m).await?;
    if ctx.json() {
        return print_json(&m);
    }
    println_out(&format!("Added {}. {}", m.name, how_it_went(&m)))
}

async fn remove(ctx: &Ctx, client: &Client, value: &str) -> CliResult {
    let machines = all(client).await?;
    let m = find(&machines, value)?;
    client
        .call::<MachineRemove>(MachineRemoveParams {
            machine_id: m.id.clone(),
            idempotency_key: None,
        })
        .await?;
    if ctx.json() {
        return print_json(&json!({"removed": m}));
    }
    println_out(&format!(
        "Removed {}. Its projects and sessions are no longer listed here; nothing on it changed.",
        m.name
    ))
}

async fn connect(ctx: &Ctx, client: &Client, value: &str) -> CliResult {
    let machines = all(client).await?;
    let m = find(&machines, value)?;
    let m = client
        .call::<MachineConnect>(MachineConnectParams {
            machine_id: m.id.clone(),
            idempotency_key: None,
        })
        .await?
        .machine;
    let m = settled(client, m).await?;
    if ctx.json() {
        return print_json(&m);
    }
    println_out(&how_it_went(&m))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(id: &str, name: &str) -> Machine {
        serde_json::from_value(json!({
            "id": id, "name": name, "target": {"ssh": {"host": name}},
            "status": "connected", "created_at": "2026-12-08T00:00:00Z",
        }))
        .unwrap()
    }

    #[test]
    fn a_computer_is_named_by_id_or_name() {
        let ms = [
            machine("mch_0000000000000001", "laptop"),
            machine("mch_0000000000000002", "box"),
        ];
        assert_eq!(find(&ms, "box").unwrap().name, "box");
        assert_eq!(find(&ms, "mch_0000000000000001").unwrap().name, "laptop");
        let e = find(&ms, "desk").unwrap_err();
        assert!(e.message.contains("laptop, box"), "{}", e.message);
        let e = find(&[], "desk").unwrap_err();
        assert!(e.message.contains("none has been added"), "{}", e.message);
        let twice = [
            machine("mch_0000000000000001", "laptop"),
            machine("mch_0000000000000002", "laptop"),
        ];
        let e = find(&twice, "laptop").unwrap_err();
        assert!(e.message.contains("more than one"), "{}", e.message);
        assert!(e.message.contains("mch_0000000000000002"), "{}", e.message);
    }
}
