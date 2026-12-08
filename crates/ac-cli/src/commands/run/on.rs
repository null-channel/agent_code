//! `--on COMPUTER` where a session starts: the session runs in that
//! computer's checkout of the project's repository.
//!
//! Projects on different computers with the same `remote.key` are
//! checkouts of one repository. When the computer has none yet, one is
//! cloned there first (`project/create` with the remote's URL, which also
//! returns an existing one), and the session starts in it. A project with
//! no remote runs only where its directory is.

use ac_client::Client;
use ac_protocol::methods::ProjectCreateParams;
use ac_protocol::model::Project;

use crate::commands::{create, machines, projects};
use crate::error::{CliError, CliResult};
use crate::output::eprintln_err;

/// The project to start the session in: `project` itself when `on` is its
/// own computer, else the checkout of its repository on `on`, cloned there
/// first when there is none.
pub async fn checkout(client: &Client, project: Project, on: &str) -> CliResult<Project> {
    let Some(machine) = machines::place(client, on).await? else {
        // The server's own computer.
        if project.machine_id.is_none() {
            return Ok(project);
        }
        return here(client, project).await;
    };
    if project.machine_id.as_ref() == Some(&machine.id) {
        return Ok(project);
    }
    machines::connected(&machine)?;
    let remote = project.remote.clone().ok_or_else(|| no_remote(&project))?;
    let there = projects::all(client)
        .await?
        .into_iter()
        .filter(|p| p.machine_id.as_ref() == Some(&machine.id))
        .filter(|p| p.remote.as_ref().is_some_and(|r| r.key == remote.key))
        .min_by_key(|p| p.archived);
    if let Some(p) = there {
        return Ok(p);
    }
    create::require_create(client, Some(&machine))?;
    eprintln_err(&format!(
        "agentcode: {} has no checkout of {} yet; cloning it there (this can take a while)",
        machine.name, remote.url
    ));
    let p = create::call(
        client,
        ProjectCreateParams {
            url: Some(remote.url.clone()),
            machine_id: Some(machine.id.clone()),
            ..ProjectCreateParams::default()
        },
    )
    .await?;
    eprintln_err(&format!(
        "agentcode: cloned into {} on {}",
        p.root, machine.name
    ));
    Ok(p)
}

/// The server's own checkout of a project from another computer.
async fn here(client: &Client, project: Project) -> CliResult<Project> {
    let remote = project.remote.clone().ok_or_else(|| no_remote(&project))?;
    let found = projects::all(client)
        .await?
        .into_iter()
        .filter(|p| p.machine_id.is_none())
        .filter(|p| p.remote.as_ref().is_some_and(|r| r.key == remote.key))
        .min_by_key(|p| p.archived);
    if let Some(p) = found {
        return Ok(p);
    }
    create::require_create(client, None)?;
    eprintln_err(&format!(
        "agentcode: no checkout of {} here yet; cloning it (this can take a while)",
        remote.url
    ));
    create::call(
        client,
        ProjectCreateParams {
            url: Some(remote.url),
            ..ProjectCreateParams::default()
        },
    )
    .await
}

fn no_remote(project: &Project) -> CliError {
    CliError::new(format!(
        "{} has no remote (`origin`), so it runs only on the computer its directory is on; \
         push it to a repository to run it elsewhere",
        project.name
    ))
}
