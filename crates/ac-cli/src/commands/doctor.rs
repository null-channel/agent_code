//! `agentcode doctor`: git, Node and the Claude driver's files, the
//! directories and their permissions, whether a server is reachable, each
//! agent's install and sign-in state as its probe reports it, and whether
//! the current directory's project has its own agent configuration that is
//! not trusted.
//!
//! Like the other commands it starts a local server when none is running,
//! unless `--no-start` says not to. It exits 1 when a check failed
//! outright; warnings (an agent not installed, no server reachable) do not
//! fail it.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::Command;

use ac_protocol::ProjectId;
use ac_protocol::model::{AgentInfo, Availability};
use serde::Serialize;

use super::Ctx;
use super::list::{agent_list, availability_state};
use super::projects;
use crate::claude;
use crate::error::{CliError, CliResult};
use crate::output::{Table, print_json, println_out, stdout_is_terminal};
use crate::remote::{self, Target};

/// The oldest Node the Claude driver runs on.
const NODE_MAJOR: u32 = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
struct Check {
    check: String,
    status: Level,
    detail: String,
}

fn check(list: &mut Vec<Check>, name: impl Into<String>, status: Level, detail: impl Into<String>) {
    list.push(Check {
        check: name.into(),
        status,
        detail: detail.into(),
    });
}

/// The first line a program prints for `--version`, or why it could not run.
fn version_of(program: &str) -> Result<String, String> {
    match Command::new(program).arg("--version").output() {
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_owned()),
        Ok(o) => Err(format!("`{program} --version` exited with {}", o.status)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("`{program}` is not on PATH"))
        }
        Err(e) => Err(format!("`{program}`: {e}")),
    }
}

fn node_major(version: &str) -> Option<u32> {
    version
        .trim()
        .trim_start_matches('v')
        .split('.')
        .next()?
        .parse()
        .ok()
}

fn dir_check(list: &mut Vec<Check>, name: &str, dir: &Path, private: bool) {
    let meta = match std::fs::metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            check(
                list,
                name,
                Level::Ok,
                format!("{} (not created yet)", dir.display()),
            );
            return;
        }
        Err(e) => {
            check(list, name, Level::Fail, format!("{}: {e}", dir.display()));
            return;
        }
    };
    let mode = meta.permissions().mode() & 0o777;
    let uid = ac_net::current_uid();
    let detail = format!("{} (mode {mode:o})", dir.display());
    if !meta.is_dir() {
        check(
            list,
            name,
            Level::Fail,
            format!("{} is not a directory", dir.display()),
        );
    } else if meta.uid() != uid {
        check(
            list,
            name,
            Level::Fail,
            format!("{detail} is owned by uid {}, not you", meta.uid()),
        );
    } else if mode & 0o022 != 0 {
        check(
            list,
            name,
            Level::Fail,
            format!("{detail}: others can write to it"),
        );
    } else if private && mode & 0o077 != 0 {
        check(
            list,
            name,
            Level::Warn,
            format!("{detail}: others can read it; 700 is advised"),
        );
    } else {
        check(list, name, Level::Ok, detail);
    }
}

fn agent_line(a: &AgentInfo) -> (Level, String) {
    let p = a.probe.as_ref();
    let version = p.and_then(|p| p.version.as_deref()).unwrap_or("");
    let message = p.and_then(|p| p.message.as_deref()).unwrap_or("");
    // The same words as `agentcode agents`.
    let level = match &a.availability {
        Availability::Available => Level::Ok,
        _ => Level::Warn,
    };
    let state = availability_state(&a.availability);
    let mut detail = format!("{} ({}): {state}", a.name, a.driver);
    if !version.is_empty() {
        detail.push_str(&format!(", version {version}"));
    }
    if !message.is_empty() {
        detail.push_str(&format!("; {message}"));
    }
    (level, detail)
}

/// The current directory's project: the server's project holding the
/// directory (the one `run` would use) or, on the local server, the
/// directory itself when no project holds it yet (as `run` would add it).
struct CurrentProject {
    root: String,
    /// It has its own configuration (`.agentcode/`).
    local_config: bool,
    trusted: bool,
    /// The server's project, when one holds the directory.
    id: Option<ProjectId>,
}

/// The [`CurrentProject`]; `None` when there is none or it cannot be told.
async fn current_project(client: &ac_client::Client, target: &Target) -> Option<CurrentProject> {
    let dir = projects::directory(None).ok()?;
    if let Ok(Some(p)) = projects::holding(client, &dir).await {
        return Some(CurrentProject {
            root: p.root,
            local_config: p.local_config,
            trusted: p.trusted,
            id: Some(p.id),
        });
    }
    match target {
        Target::Local { .. } => Some(CurrentProject {
            root: dir.to_string_lossy().into_owned(),
            local_config: ac_server::config::has_project_config(&dir),
            trusted: false,
            id: None,
        }),
        _ => None,
    }
}

/// `agentcode doctor`.
pub async fn doctor(ctx: &Ctx) -> CliResult {
    let mut list = Vec::new();
    match version_of("git") {
        Ok(v) => check(&mut list, "git", Level::Ok, v),
        Err(e) => check(
            &mut list,
            "git",
            Level::Fail,
            format!("{e}; checkpoints and worktrees need git"),
        ),
    }

    let config = ac_server::config::load(ctx.dirs.config_paths());
    let (other, data_dir) = match &config {
        Ok(c) => (c.other.clone(), c.paths.data_dir.clone()),
        Err(e) => {
            check(&mut list, "config", Level::Fail, e.to_string());
            (toml::Table::new(), ctx.dirs.data_dir.clone())
        }
    };
    if let Ok(c) = &config {
        check(
            &mut list,
            "config",
            Level::Ok,
            c.paths.config_file().display().to_string(),
        );
        for p in &c.problems {
            check(&mut list, "agent file", Level::Warn, p.to_string());
        }
    }

    let bridge = claude::locate(&other);
    match version_of(&bridge.node) {
        Ok(v) if node_major(&v).is_some_and(|m| m >= NODE_MAJOR) => {
            check(
                &mut list,
                "node",
                Level::Ok,
                format!("{v} (for the Claude agent)"),
            );
        }
        Ok(v) => check(
            &mut list,
            "node",
            Level::Warn,
            format!("{v}: the Claude agent needs Node {NODE_MAJOR} or newer"),
        ),
        Err(e) => check(
            &mut list,
            "node",
            Level::Warn,
            format!("{e}; only the Claude agent needs it"),
        ),
    }
    if bridge.found {
        let sdk = bridge
            .main
            .parent()
            .and_then(Path::parent)
            .map(|d| d.join("node_modules/@anthropic-ai/claude-agent-sdk"));
        match sdk {
            Some(s) if !s.is_dir() => check(
                &mut list,
                "claude driver",
                Level::Warn,
                format!(
                    "{} ({}), but its SDK is missing at {}; run `pnpm install`",
                    bridge.main.display(),
                    bridge.source,
                    s.display()
                ),
            ),
            _ => check(
                &mut list,
                "claude driver",
                Level::Ok,
                format!("{} ({})", bridge.main.display(), bridge.source),
            ),
        }
    } else {
        let detail = bridge.missing().unwrap_or_else(|| {
            format!(
                "{} appeared while checking; run doctor again",
                bridge.main.display()
            )
        });
        check(&mut list, "claude driver", Level::Warn, detail);
    }

    dir_check(&mut list, "config dir", &ctx.dirs.config_dir, false);
    dir_check(&mut list, "data dir", &data_dir, true);
    if let Some(sock_dir) = ctx.dirs.socket.parent() {
        dir_check(&mut list, "socket dir", sock_dir, true);
    }

    // Like the other commands, start a local server when none runs (unless
    // `--no-start`), so the agents get checked.
    let target = remote::target::resolve(&ctx.global, &ctx.dirs, true)?;
    match remote::client(&target, &ctx.dirs).await {
        Ok(client) => {
            let identity = client.handshake().map(|h| h.initialize.server.clone());
            let version = identity
                .as_ref()
                .map(|s| s.version.clone())
                .unwrap_or_default();
            let built = identity.as_ref().and_then(|s| s.built_at);
            let built_text = built.map(|t| format!(", built {t}")).unwrap_or_default();
            check(
                &mut list,
                "server",
                Level::Ok,
                format!(
                    "{} is reachable (version {version}{built_text})",
                    target.describe()
                ),
            );
            // A server keeps running across an update: what the new program's
            // server can do is not there until the old one is replaced.
            let local = matches!(target, remote::Target::Local { .. });
            let mine = crate::build_time::built_at();
            if local && super::stop::is_older(built, mine) == Some(true) {
                check(
                    &mut list,
                    "server build",
                    Level::Warn,
                    "the server was built before this program (or does not say when), so it is \
                     from an older version; `agentcode stop --if-older` stops it, and the next \
                     command starts the new one"
                        .to_owned(),
                );
            }
            let project = current_project(&client, &target).await;
            if let Some(CurrentProject {
                root,
                local_config: true,
                trusted: false,
                ..
            }) = &project
            {
                check(
                    &mut list,
                    "project",
                    Level::Warn,
                    format!(
                        "{root} has its own agent configuration (.agentcode/) that is not \
                         trusted, so it is ignored; `agentcode projects config` shows it and \
                         `agentcode projects trust` trusts it"
                    ),
                );
            }
            // The agents as a session in this project would run them: the
            // same entries (a trusted project's own agents included), each
            // checked in the project's root.
            let pid = project.and_then(|p| p.id);
            match agent_list(&client, true, pid.as_ref()).await {
                Ok(agents) => {
                    for a in &agents {
                        let (level, detail) = agent_line(a);
                        check(&mut list, format!("agent {}", a.id), level, detail);
                    }
                }
                Err(e) => check(&mut list, "agents", Level::Warn, e.message),
            }
            client.close();
        }
        Err(e) => check(
            &mut list,
            "server",
            Level::Warn,
            format!("{}; agents were not checked", e.message),
        ),
    }

    let failed = list.iter().any(|c| c.status == Level::Fail);
    if ctx.json() {
        print_json(&list)?;
    } else {
        let mut t = Table::new(["CHECK", "STATUS", "DETAIL"]);
        for c in &list {
            let s = match c.status {
                Level::Ok => "ok",
                Level::Warn => "warn",
                Level::Fail => "FAIL",
            };
            t.row([c.check.clone(), s.to_owned(), c.detail.clone()]);
        }
        println_out(&t.render(stdout_is_terminal()))?;
    }
    if failed {
        return Err(CliError::new(""));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_node_versions() {
        assert_eq!(node_major("v22.3.1"), Some(22));
        assert_eq!(node_major("18.0.0\n"), Some(18));
        assert_eq!(node_major("node"), None);
    }

    /// An agent whose program started but never answered is failing, with
    /// the reason, in the same words `agentcode agents` uses.
    #[test]
    fn a_failing_agent_says_so_with_the_reason() {
        let a = AgentInfo {
            id: "x".into(),
            driver: "acp".into(),
            name: "X".into(),
            description: None,
            availability: Availability::Error,
            probed_at: None,
            probe: Some(ac_protocol::driver::ProbeReport {
                installed: true,
                message: Some("the agent did not answer `initialize`".into()),
                ..Default::default()
            }),
            models: Vec::new(),
            config: Vec::new(),
            capabilities: Default::default(),
            permission_rules_enforced: None,
            origin: None,
        };
        let (level, detail) = agent_line(&a);
        assert_eq!(level, Level::Warn);
        assert!(
            detail.contains(&availability_state(&a.availability)),
            "{detail}"
        );
        assert!(detail.contains("failing"), "{detail}");
        assert!(!detail.contains("ready"), "{detail}");
        assert!(detail.contains("did not answer"), "{detail}");
    }
}
