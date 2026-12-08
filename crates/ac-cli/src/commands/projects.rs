//! `agentcode projects`: the list, and trusting a project's own
//! configuration (`.agentcode/config.toml`, `.agentcode/agents/*.md`).
//!
//! - `projects` lists projects in the server's order, with whether each is
//!   trusted and has its own configuration, and which computer each is on
//!   when some are on another one. Archived projects are left out unless
//!   `--all`, which marks them.
//! - `projects create NAME|URL` is in [`super::create`].
//! - `projects archive [PATH]` and `projects unarchive [PATH]` set the
//!   project's archived flag.
//! - `projects trust [PATH]` shows what trusting loads (the server reads the
//!   files; nothing runs), asks with No as the default, then trusts exactly
//!   what it showed (the preview's digest goes with `project/trust`, which
//!   refuses when the files changed meanwhile).
//!   `--yes` skips the question; without a terminal on standard input and
//!   without `--yes` it refuses. A directory no project holds is added.
//! - `projects untrust [PATH]` stops loading the files.
//! - `projects config [PATH]` shows the same preview and changes nothing.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use ac_client::Client;
use ac_protocol::methods::{
    ProjectAdd, ProjectAddParams, ProjectConfig, ProjectConfigParams, ProjectConfigResult,
    ProjectList, ProjectListParams, ProjectTrust, ProjectTrustParams, ProjectUpdate,
    ProjectUpdateParams,
};
use ac_protocol::model::Project;
use ac_protocol::{ErrorCode, ProjectId};
use serde_json::json;

use super::Ctx;
use super::preview::{render, summary};
use crate::cli::{ProjectsArgs, ProjectsCommand};
use crate::error::{CliError, CliResult, EXIT_NEEDS_INPUT};
use crate::output::{Table, print_json, println_out};

/// `agentcode projects ...`.
pub async fn projects(ctx: &Ctx, args: ProjectsArgs) -> CliResult {
    match args.command {
        None => list(ctx, args.all).await,
        Some(ProjectsCommand::Create(a)) => super::create::create(ctx, a).await,
        Some(ProjectsCommand::Trust { path, yes }) => trust(ctx, path, yes).await,
        Some(ProjectsCommand::Untrust { path }) => untrust(ctx, path).await,
        Some(ProjectsCommand::Config { path }) => config(ctx, path).await,
        Some(ProjectsCommand::Archive { path }) => set_archived(ctx, path, true).await,
        Some(ProjectsCommand::Unarchive { path }) => set_archived(ctx, path, false).await,
    }
}

fn yes_no(b: bool) -> String {
    if b { "yes" } else { "no" }.to_owned()
}

async fn list(ctx: &Ctx, include_archived: bool) -> CliResult {
    let client = ctx.client().await?;
    // In the server's order (`project/list`), which every client shares.
    let projects: Vec<Project> = all(&client)
        .await?
        .into_iter()
        .filter(|p| include_archived || !p.archived)
        .collect();
    if ctx.json() {
        return print_json(&projects);
    }
    // Which computer, only when some project is on another one.
    let elsewhere = projects.iter().any(|p| p.machine_id.is_some());
    let names = if elsewhere {
        super::machines::names(&client).await?
    } else {
        Default::default()
    };
    let mut header = vec!["ID", "NAME"];
    if elsewhere {
        header.push("COMPUTER");
    }
    header.extend(["GIT", "TRUSTED", "OWN CONFIG", "ROOT"]);
    let mut t = Table::new(header);
    for p in &projects {
        let mut name = p.name.clone();
        if p.archived {
            name.push_str(" (archived)");
        }
        let mut row = vec![p.id.to_string(), name];
        if elsewhere {
            row.push(super::list::computer(&names, p.machine_id.as_ref()));
        }
        row.extend([
            yes_no(p.git),
            yes_no(p.trusted),
            yes_no(p.local_config),
            p.root.clone(),
        ]);
        t.row(row);
    }
    t.print_or("No projects.")
}

/// Every project, archived included, in the server's order.
pub async fn all(client: &Client) -> CliResult<Vec<Project>> {
    Ok(client
        .call::<ProjectList>(ProjectListParams {})
        .await?
        .projects)
}

/// `path` (default: the current directory), resolved.
pub fn directory(path: Option<&Path>) -> CliResult<PathBuf> {
    let dir = match path {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir()?,
    };
    dir.canonicalize()
        .map_err(|e| CliError::new(format!("{}: {e}", dir.display())))
}

/// The project holding `dir` (the one with the longest root), if any.
pub async fn holding(client: &Client, dir: &Path) -> CliResult<Option<Project>> {
    Ok(all(client)
        .await?
        .into_iter()
        .filter(|p| dir.starts_with(Path::new(&p.root)))
        .max_by_key(|p| p.root.len()))
}

/// The project holding `dir`, adding `dir` as a project when none does.
pub async fn holding_or_added(client: &Client, dir: &Path) -> CliResult<Project> {
    if let Some(p) = holding(client, dir).await? {
        return Ok(p);
    }
    Ok(client
        .call::<ProjectAdd>(ProjectAddParams {
            machine_id: None,
            root: dir.to_string_lossy().into_owned(),
            name: None,
            idempotency_key: None,
        })
        .await?
        .project)
}

/// The project a `--project` value names: a project id, or a directory in
/// a project.
pub async fn named(client: &Client, value: &str) -> CliResult<Project> {
    if let Ok(id) = ProjectId::parse(value)
        && let Some(p) = all(client).await?.into_iter().find(|p| p.id == id)
    {
        return Ok(p);
    }
    let dir = directory(Some(Path::new(value)))?;
    holding(client, &dir).await?.ok_or_else(|| no_project(&dir))
}

fn no_project(dir: &Path) -> CliError {
    CliError::new(format!(
        "no project holds {}; `agentcode projects trust {}` adds it (showing what it would load first)",
        dir.display(),
        dir.display()
    ))
}

async fn preview(client: &Client, project: &Project) -> CliResult<ProjectConfigResult> {
    Ok(client
        .call::<ProjectConfig>(ProjectConfigParams {
            project_id: project.id.clone(),
        })
        .await?)
}

/// `project/trust` without a digest.
async fn set_trusted(client: &Client, project: &Project, trusted: bool) -> CliResult<Project> {
    Ok(client
        .call::<ProjectTrust>(ProjectTrustParams {
            project_id: project.id.clone(),
            trusted,
            digest: None,
            idempotency_key: None,
        })
        .await?
        .project)
}

/// Why trusting did not happen: the files changed after they were shown.
fn changed_after_shown(project: &Project) -> CliError {
    CliError::new(format!(
        "not trusting: the project's own configuration changed after it was shown; run \
         `agentcode projects trust {}` again to see it as it is now",
        shell_word(&project.root)
    ))
}

/// Trusts exactly what `shown` previewed: the server refuses when the files
/// no longer match its digest. A server too old to give a digest is asked
/// for the preview again instead, which narrows the window but cannot close
/// it.
async fn trust_shown(
    client: &Client,
    project: &Project,
    shown: &ProjectConfigResult,
) -> CliResult<Project> {
    let Some(digest) = shown.digest.clone() else {
        if preview(client, project).await? != *shown {
            return Err(changed_after_shown(project));
        }
        return set_trusted(client, project, true).await;
    };
    let call = client
        .call::<ProjectTrust>(ProjectTrustParams {
            project_id: project.id.clone(),
            trusted: true,
            digest: Some(digest),
            idempotency_key: None,
        })
        .await;
    match call {
        Ok(r) => Ok(r.project),
        Err(ac_client::CallError::Rpc(e)) if e.code == ErrorCode::CONFLICT => {
            Err(changed_after_shown(project))
        }
        Err(e) => Err(e.into()),
    }
}

async fn config(ctx: &Ctx, path: Option<PathBuf>) -> CliResult {
    let dir = directory(path.as_deref())?;
    let client = ctx.client().await?;
    let project = holding(&client, &dir)
        .await?
        .ok_or_else(|| no_project(&dir))?;
    let r = preview(&client, &project).await?;
    if ctx.json() {
        return print_json(&json!({"project": project, "config": r}));
    }
    println_out(&render(&project, &r))
}

const QUESTION: &str = "\nTrusting this project lets the files above define agents, the commands \
the server runs for them, their permission rules and MCP servers, for this project. Trust stays \
until you run `agentcode projects untrust`.\n\nTrust this project? [y/N] ";

async fn ask() -> CliResult<bool> {
    eprint!("{QUESTION}");
    let line = tokio::task::spawn_blocking(|| {
        let mut s = String::new();
        std::io::stdin().read_line(&mut s).map(|_| s)
    })
    .await
    .map_err(|e| CliError::new(e.to_string()))??;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// `text` as one shell word: as it is when it holds only safe characters,
/// otherwise in single quotes.
fn shell_word(text: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "/._-+:@%,=".contains(c);
    if !text.is_empty() && text.chars().all(safe) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

async fn trust(ctx: &Ctx, path: Option<PathBuf>, yes: bool) -> CliResult {
    let dir = directory(path.as_deref())?;
    let client = ctx.client().await?;
    let project = holding_or_added(&client, &dir).await?;
    let r = preview(&client, &project).await?;
    let shown = render(&project, &r);
    if ctx.json() {
        if !yes && !r.trusted {
            return Err(CliError::with_code(
                "not trusting without --yes: --json prints no question",
                EXIT_NEEDS_INPUT,
            ));
        }
    } else {
        println_out(&shown)?;
        if !r.trusted && !r.files.is_empty() {
            println_out(&format!("\n{}", summary(&r)))?;
        }
    }
    if r.trusted {
        if ctx.json() {
            return print_json(&json!({"project": project, "config": r, "changed": false}));
        }
        return println_out("\nThe project is already trusted.");
    }
    if !yes {
        // The command names the project's root: run from elsewhere, a bare
        // `trust --yes` would trust another project, unseen.
        if !std::io::stdin().is_terminal() {
            return Err(CliError::with_code(
                format!(
                    "not trusting: there is no terminal to confirm on; read the above and run \
                     `agentcode projects trust --yes {}` to trust without asking",
                    shell_word(&project.root)
                ),
                EXIT_NEEDS_INPUT,
            ));
        }
        if !ask().await? {
            return println_out("Not trusted. The project's own configuration stays ignored.");
        }
    }
    // What is trusted is exactly what was shown: the preview's digest goes
    // with the call, and files changed meanwhile are refused.
    let project = trust_shown(&client, &project, &r).await?;
    if ctx.json() {
        return print_json(&json!({"project": project, "config": r, "changed": true}));
    }
    println_out("Trusted. The server now loads this project's own configuration.")
}

async fn untrust(ctx: &Ctx, path: Option<PathBuf>) -> CliResult {
    let dir = directory(path.as_deref())?;
    let client = ctx.client().await?;
    let project = holding(&client, &dir)
        .await?
        .ok_or_else(|| no_project(&dir))?;
    let changed = project.trusted;
    let project = set_trusted(&client, &project, false).await?;
    if ctx.json() {
        return print_json(&json!({"project": project, "changed": changed}));
    }
    if changed {
        println_out(
            "No longer trusted. The project's own configuration is ignored; sessions on its agents \
             finish a running turn and then stop.",
        )
    } else {
        println_out("The project was not trusted; nothing changed.")
    }
}

async fn set_archived(ctx: &Ctx, path: Option<PathBuf>, archived: bool) -> CliResult {
    let dir = directory(path.as_deref())?;
    let client = ctx.client().await?;
    let project = holding(&client, &dir)
        .await?
        .ok_or_else(|| no_project(&dir))?;
    let changed = project.archived != archived;
    let project = client
        .call::<ProjectUpdate>(ProjectUpdateParams {
            project_id: project.id.clone(),
            archived: Some(archived),
            idempotency_key: None,
        })
        .await?
        .project;
    if ctx.json() {
        return print_json(&json!({"project": project, "changed": changed}));
    }
    let text = match (archived, changed) {
        (true, true) => format!(
            "Archived {}. It and its sessions are left out of the lists; nothing was deleted. \
             `agentcode projects unarchive {}` brings it back.",
            project.name,
            shell_word(&project.root)
        ),
        (true, false) => "The project was already archived; nothing changed.".to_owned(),
        (false, true) => format!("Unarchived {}.", project.name),
        (false, false) => "The project was not archived; nothing changed.".to_owned(),
    };
    println_out(&text)
}

#[cfg(test)]
mod tests {
    use super::shell_word;

    #[test]
    fn a_root_is_one_shell_word() {
        assert_eq!(shell_word("/home/u/src/app-1"), "/home/u/src/app-1");
        assert_eq!(shell_word("/tmp/a b"), "'/tmp/a b'");
        assert_eq!(shell_word("/tmp/it's;rm"), r"'/tmp/it'\''s;rm'");
        assert_eq!(shell_word(""), "''");
    }
}
