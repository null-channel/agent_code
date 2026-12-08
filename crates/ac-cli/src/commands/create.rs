//! `agentcode projects create NAME|URL`: a project from a name (a new
//! directory, a git repository unless asked otherwise, optionally backed by
//! a new GitHub repository) or from a repository's address (a clone), here
//! or on another computer (`project/create`).
//!
//! What is typed is a repository's address when `git clone` would take it
//! as a URL (`scheme://...`, `user@host:path`, `host:path`); anything else
//! is a name. A clone of a repository that is already a project there
//! returns that project. The call can take minutes: it has no time limit,
//! and what is happening is said on stderr.

use std::path::Path;

use ac_client::Client;
use ac_protocol::methods::{
    ProjectCapabilities, ProjectCreate, ProjectCreateParams, RepositoryKind, RepositoryVisibility,
};
use ac_protocol::model::{Machine, Project};
use serde_json::json;

use super::{Ctx, capabilities, machines, without_time_limit};
use crate::cli::ProjectsCreateArgs;
use crate::error::{CliError, CliResult};
use crate::output::{eprintln_err, print_json, println_out};
use crate::remote::Target;

/// True when `git clone` takes `text` as a URL rather than a path:
/// `scheme://...`, or the scp form `[user@]host:path` (a `:` with no `/`
/// before it).
pub fn is_url(text: &str) -> bool {
    if let Some(i) = text.find("://") {
        let scheme = &text[..i];
        let mut chars = scheme.chars();
        if chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        {
            return true;
        }
    }
    match text.find(':') {
        Some(colon) => colon > 0 && !text[..colon].contains('/'),
        None => false,
    }
}

/// " on NAME" for another computer, nothing for the server's own.
pub fn on_text(machine: Option<&Machine>) -> String {
    machine.map_or_else(String::new, |m| format!(" on {}", m.name))
}

/// What the computer can do to make a project: the server's own from the
/// handshake, another's from its last handshake.
fn project_caps(client: &Client, machine: Option<&Machine>) -> ProjectCapabilities {
    match machine {
        None => capabilities(client).projects,
        Some(m) => m
            .capabilities
            .as_ref()
            .map(|c| c.projects.clone())
            .unwrap_or_default(),
    }
}

/// Fails unless the computer can make projects (`project/create`).
pub fn require_create(client: &Client, machine: Option<&Machine>) -> CliResult {
    if project_caps(client, machine).create {
        return Ok(());
    }
    Err(CliError::new(match machine {
        None => {
            "this server cannot make projects (its agentcode is older than this program)".to_owned()
        }
        Some(m) => format!(
            "{} cannot make projects (its agentcode is older than this program)",
            m.name
        ),
    }))
}

/// The directory to make the project in, as `project/create` takes it:
/// absolute or `~/...` as given; a relative one is made absolute from the
/// current directory when the server is on this computer.
fn directory(ctx: &Ctx, dir: &str, machine: Option<&Machine>) -> CliResult<String> {
    if dir.starts_with('/') || dir.starts_with("~/") {
        return Ok(dir.to_owned());
    }
    let local = machine.is_none() && matches!(ctx.target()?, Target::Local { .. });
    if !local {
        return Err(CliError::new(
            "--dir must be absolute or begin with `~/` for a project on another computer",
        ));
    }
    let abs = std::env::current_dir()?.join(Path::new(dir));
    Ok(abs.to_string_lossy().into_owned())
}

/// Calls `project/create` without a time limit.
pub async fn call(client: &Client, params: ProjectCreateParams) -> CliResult<Project> {
    Ok(client
        .call_with::<ProjectCreate>(params, without_time_limit())
        .await?
        .project)
}

/// `agentcode projects create`.
pub async fn create(ctx: &Ctx, args: ProjectsCreateArgs) -> CliResult {
    let client = ctx.client().await?;
    let machine = match &args.on {
        Some(v) => machines::place(&client, v).await?,
        None => None,
    };
    if let Some(m) = &machine {
        machines::connected(m)?;
    }
    require_create(&client, machine.as_ref())?;
    let on = on_text(machine.as_ref());
    let url = is_url(&args.what);
    let mut params = ProjectCreateParams {
        machine_id: machine.as_ref().map(|m| m.id.clone()),
        directory: args
            .dir
            .as_deref()
            .map(|d| directory(ctx, d, machine.as_ref()))
            .transpose()?,
        ..ProjectCreateParams::default()
    };
    if url {
        if args.github || args.local || args.none || args.public {
            return Err(CliError::new(
                "--github, --local, --none and --public are for a new project from a name; a \
                 clone keeps the repository it comes from",
            ));
        }
        params.url = Some(args.what.clone());
    } else {
        if args.what.contains('/') {
            return Err(CliError::new(format!(
                "`{}` is neither a name nor a repository's address: a name holds no `/`; for a \
                 repository in a directory, give it as file://PATH",
                args.what
            )));
        }
        if args.github && !project_caps(&client, machine.as_ref()).github {
            return Err(CliError::new(format!(
                "{} cannot make a GitHub repository: it did not find the `gh` program",
                machine.as_ref().map_or("this server", |m| m.name.as_str())
            )));
        }
        params.name = Some(args.what.clone());
        params.repository = if args.github {
            Some(RepositoryKind::Github)
        } else if args.local {
            Some(RepositoryKind::Local)
        } else if args.none {
            Some(RepositoryKind::None)
        } else {
            None
        };
        if args.public {
            params.visibility = Some(RepositoryVisibility::Public);
        }
    }
    let before: Vec<_> = super::projects::all(&client)
        .await?
        .into_iter()
        .map(|p| p.id)
        .collect();
    if url {
        eprintln_err(&format!(
            "agentcode: cloning {}{on}; this can take a while",
            args.what
        ));
    } else if args.github {
        eprintln_err(&format!(
            "agentcode: making {}{on} with a new GitHub repository",
            args.what
        ));
    } else {
        eprintln_err(&format!("agentcode: making {}{on}", args.what));
    }
    let project = call(&client, params).await?;
    let existed = before.contains(&project.id);
    if ctx.json() {
        return print_json(&json!({"project": project, "created": !existed}));
    }
    let mut text = if existed {
        format!(
            "{} is already a project{on}, in {}; nothing was cloned.",
            project.name, project.root
        )
    } else {
        format!("Created {}{on} in {}.", project.name, project.root)
    };
    if let Some(r) = &project.remote {
        text.push_str(&format!("\nIts repository: {}", r.url));
    }
    println_out(&text)
}

#[cfg(test)]
mod tests {
    use super::is_url;

    #[test]
    fn what_git_clone_takes_as_a_url() {
        for url in [
            "https://github.com/me/app.git",
            "ssh://git@host:2222/me/app",
            "file:///srv/git/app.git",
            "git+ssh://host/app",
            "git@github.com:me/app.git",
            "host:path/app",
            "box:app",
        ] {
            assert!(is_url(url), "{url}");
        }
        for name in [
            "app",
            "my-app_2",
            "/srv/git/app.git",
            "./app",
            "dir/with:colon",
            ":app",
        ] {
            assert!(!is_url(name), "{name}");
        }
    }
}
