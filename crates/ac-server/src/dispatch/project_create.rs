//! `project/create`: a project from a name or from a repository's URL
//! (docs/machines-and-git.md section 4; the exact behaviour is in
//! `ProjectCreateParams`' documentation).
//!
//! The new directory is `directory` (or `[projects] dir`, `~/code` by
//! default) followed by the name. With a URL it is cloned there, unless the
//! work is done already (a project with the same `remote.key`, or a clone
//! of the repository in that directory). From a name it is made, with a
//! git repository (`local`, the default), a git repository and a GitHub
//! repository as its `origin` (`github`, through `gh`), or nothing
//! (`none`). When `git` or `gh` fails, the directories the call made are
//! removed and nothing is added. The project is then added and published
//! exactly as `project/add` does it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ac_protocol::methods::{
    ProjectAddParams, ProjectAddResult, ProjectCapabilities, ProjectCreateParams,
    ProjectCreateResult, RepositoryKind, RepositoryVisibility,
};
use ac_protocol::model::{Project, ProjectRemote, Scope};
use ac_protocol::{ErrorObject, MachineId};
use ac_workspace::RemoteGit;
use ac_workspace::remote_url::{is_directory_url, project_remote, repository_name};
use serde_json::Value;

use super::{Ctx, Reply, ok};
use crate::server::Shared;
use crate::server::browse::expand_tilde;
use crate::services::remote::{GITHUB, blocking, forget_remote, gh_program, remote_git};

/// The capability named when the server cannot make projects (no git).
const CREATE: &str = "projects.create";
/// The longest name, in bytes.
const MAX_NAME: usize = 100;

/// What this server can do to make a project (`capabilities.projects`).
pub(crate) fn capabilities(shared: &Arc<Shared>) -> ProjectCapabilities {
    let create = shared.services.workspace.git().is_some();
    ProjectCapabilities {
        create,
        github: create && gh_program(shared).is_some(),
    }
}

// CONTRACT: project/github_owners and ProjectCreateParams.github_owner
// are local extensions until the protocol includes owner selection.
pub(super) const GITHUB_OWNERS: &str = "project/github_owners";

pub(super) async fn github_owners(ctx: &Ctx<'_>, raw: &Value) -> Result<Reply, ErrorObject> {
    if !ctx.conn.scopes.contains(&Scope::Operate) {
        return Err(ErrorObject::forbidden(Scope::Operate));
    }
    #[derive(serde::Deserialize)]
    struct Params {
        machine_id: Option<MachineId>,
    }
    let params: Params = serde_json::from_value(raw.clone())
        .map_err(|e| ErrorObject::invalid_params(e.to_string()))?;
    if let Some(mid) = params.machine_id {
        return crate::relay::route::route(
            ctx.shared,
            ctx.conn,
            ctx.out,
            &ctx.id,
            GITHUB_OWNERS,
            raw,
        )
        .await
        .unwrap_or_else(|| Err(ErrorObject::not_found(mid.as_str())));
    }
    let rg = remote_git(ctx.shared)
        .filter(|rg| rg.gh.is_some())
        .ok_or_else(|| ErrorObject::unsupported(GITHUB))?;
    let (login, organizations) = blocking(move || rg.github_owners())
        .await?
        .map_err(|e| e.to_error_object())?;
    ok(serde_json::json!({ "login": login, "organizations": organizations }))
}

fn github_owner(
    raw: Option<&Value>,
    p: &ProjectCreateParams,
) -> Result<Option<String>, ErrorObject> {
    let Some(value) = raw.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    if p.url.is_some() || p.repository != Some(RepositoryKind::Github) {
        return Err(ErrorObject::invalid_param(
            "github_owner",
            "requires a new GitHub repository",
        ));
    }
    // A single login, never a path, hostname or command-line flag.
    let owner = value
        .as_str()
        .filter(|login| {
            login.len() <= 100
                && login
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && login
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .ok_or_else(|| ErrorObject::invalid_param("github_owner", "expected a GitHub login"))?;
    Ok(Some(owner.to_owned()))
}

/// Checks a project's name (see `ProjectCreateParams::name`).
fn check_name(name: &str, github: bool) -> Result<(), ErrorObject> {
    let bad = |why: &str| {
        Err(ErrorObject::invalid_param(
            "name",
            format!("`{name}` {why}"),
        ))
    };
    if name.is_empty() || name == "." || name == ".." {
        return bad("is not a name");
    }
    if name.len() > MAX_NAME {
        return bad("is longer than 100 bytes");
    }
    if name.contains('/') || name.chars().any(char::is_control) {
        return bad("holds `/` or a control character");
    }
    if name.starts_with('-') || name.starts_with('.') {
        return bad("begins with `-` or `.`");
    }
    if github
        && !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return bad("may hold only letters, digits, `.`, `-` and `_` for a GitHub repository");
    }
    Ok(())
}

/// `typed` (absolute, or beginning with `~/`) as an absolute path.
fn absolute(shared: &Shared, field: &str, typed: &str) -> Result<PathBuf, ErrorObject> {
    if !(typed.starts_with('/') || typed == "~" || typed.starts_with("~/")) {
        return Err(ErrorObject::invalid_param(
            field,
            format!("`{typed}` is neither absolute nor begins with `~/`"),
        ));
    }
    let full = expand_tilde(typed, shared.config.home_dir.as_deref())
        .map_err(|e| e.to_error(field, typed))?;
    Ok(PathBuf::from(full))
}

/// The directories one call made, removed again when it fails.
#[derive(Default)]
struct Made {
    /// The outermost directory the call created, if any.
    top: Option<PathBuf>,
    /// The target existed (empty) before the call.
    target_existed: bool,
}

impl Made {
    /// Creates `dir` and any missing parents, noting the outermost one.
    fn dirs(&mut self, dir: &Path) -> Result<(), ErrorObject> {
        let mut first_missing = None;
        let mut at = Some(dir);
        while let Some(d) = at {
            if d.exists() {
                break;
            }
            first_missing = Some(d.to_path_buf());
            at = d.parent();
        }
        std::fs::create_dir_all(dir).map_err(|e| {
            ErrorObject::invalid_state(format!("cannot make `{}`: {e}", dir.display()))
        })?;
        if self.top.is_none() {
            self.top = first_missing;
        }
        Ok(())
    }

    /// Removes what the call made: `target` (or, when it existed before,
    /// what is in it), then the directories above it that the call
    /// created, each only while it is empty: another call may have put
    /// something in one meanwhile.
    fn undo(&self, target: &Path) {
        if target.exists() {
            let _ = std::fs::remove_dir_all(target);
            if self.target_existed {
                let _ = std::fs::create_dir(target);
            }
        }
        let Some(top) = &self.top else { return };
        let mut at = target.parent();
        while let Some(dir) = at {
            if !dir.starts_with(top) || std::fs::remove_dir(dir).is_err() {
                break;
            }
            at = dir.parent();
        }
    }
}

fn is_empty_dir(p: &Path) -> bool {
    std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_none())
}

/// Adds `root` as `project/add` does (and publishes it when it is new).
async fn add(ctx: &mut Ctx<'_>, root: &Path, name: &str) -> Result<Project, ErrorObject> {
    let root = root.to_string_lossy().into_owned();
    forget_remote(&root);
    let params = ProjectAddParams {
        root,
        name: Some(name.to_owned()),
        machine_id: None,
        idempotency_key: None,
    };
    match super::projects::project_add(ctx, params).await? {
        Reply::Value(v) => serde_json::from_value::<ProjectAddResult>(v)
            .map(|r| r.project)
            .map_err(|e| ErrorObject::internal(format!("cannot read the added project: {e}"))),
        _ => Err(ErrorObject::internal("project/add answered unexpectedly")),
    }
}

/// A project on this machine whose remote has `key`.
async fn project_with_key(shared: &Arc<Shared>, key: &str) -> Result<Option<Project>, ErrorObject> {
    let projects = shared.db.rpc(|s| async move { s.projects().await }).await?;
    let key = key.to_owned();
    blocking(move || {
        projects.into_iter().find(|p| {
            !crate::questions::is_questions(&p.id)
                && p.machine_id.is_none()
                && crate::services::remote::project_remote(&p.root).is_some_and(|r| r.key == key)
        })
    })
    .await
}

pub(super) async fn create(
    ctx: &mut Ctx<'_>,
    p: ProjectCreateParams,
    raw_owner: Option<&Value>,
) -> Result<Reply, ErrorObject> {
    let rg = remote_git(ctx.shared).ok_or_else(|| ErrorObject::unsupported(CREATE))?;
    let owner = github_owner(raw_owner, &p)?;
    let dir_typed = p
        .directory
        .clone()
        .unwrap_or_else(|| ctx.shared.config.limits.projects.dir.clone());
    let directory = absolute(ctx.shared, "directory", &dir_typed)?;
    let project = match p.url.clone() {
        Some(url) => from_url(ctx, rg, &directory, url, p.name).await?,
        None => from_name(ctx, rg, &directory, p, owner).await?,
    };
    ok(ProjectCreateResult { project })
}

/// The URL as git is given it, and the remote it names.
fn clone_source(shared: &Shared, url: &str) -> Result<(String, ProjectRemote), ErrorObject> {
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') {
        return Err(ErrorObject::invalid_param("url", "not a URL or path"));
    }
    let url = if is_directory_url(url) && !url.starts_with("file:") {
        absolute(shared, "url", url)?.to_string_lossy().into_owned()
    } else {
        url.to_owned()
    };
    let remote = project_remote(&url, None)
        .ok_or_else(|| ErrorObject::invalid_param("url", "not a URL or path git can clone"))?;
    Ok((url, remote))
}

async fn from_url(
    ctx: &mut Ctx<'_>,
    rg: RemoteGit,
    directory: &Path,
    url: String,
    name: Option<String>,
) -> Result<Project, ErrorObject> {
    let (url, remote) = clone_source(ctx.shared, &url)?;
    let name = match name {
        Some(n) => n,
        None => repository_name(&url).ok_or_else(|| {
            ErrorObject::invalid_param("name", "the URL names no repository; give a name")
        })?,
    };
    check_name(&name, false)?;
    // 1. A project of this repository on this machine.
    if let Some(found) = project_with_key(ctx.shared, &remote.key).await? {
        let found = crate::server::arrange::unarchive_on_use(ctx.shared, found).await?;
        return Ok(crate::server::projects::one_with_local_config(found).await);
    }
    let target = directory.join(&name);
    let check = {
        let (rg, target, key) = (rg.clone(), target.clone(), remote.key.clone());
        blocking(move || -> Result<bool, ErrorObject> {
            if !target.exists() {
                return Ok(false);
            }
            // 2. Already a clone of the repository.
            if target.is_dir()
                && let Ok(Some(o)) = rg.origin(&target)
                && o.key == key
            {
                return Ok(true);
            }
            // 3. Something else is there.
            if !is_empty_dir(&target) {
                return Err(ErrorObject::conflict(format!(
                    "`{}` exists and is not a clone of that repository",
                    target.display()
                )));
            }
            Ok(false)
        })
        .await??
    };
    if !check {
        // 4. Clone it.
        let (t, u) = (target.clone(), url);
        blocking(move || -> Result<(), ErrorObject> {
            let mut made = Made {
                target_existed: t.exists(),
                ..Made::default()
            };
            if let Some(parent) = t.parent() {
                made.dirs(parent)?;
            }
            rg.clone_into(&u, &t).map_err(|e| {
                made.undo(&t);
                e.to_error_object()
            })
        })
        .await??;
    }
    add(ctx, &target, &name).await
}

async fn from_name(
    ctx: &mut Ctx<'_>,
    rg: RemoteGit,
    directory: &Path,
    p: ProjectCreateParams,
    owner: Option<String>,
) -> Result<Project, ErrorObject> {
    let name = p
        .name
        .ok_or_else(|| ErrorObject::invalid_param("name", "a name is required without `url`"))?;
    let kind = p.repository.unwrap_or(RepositoryKind::Local);
    let github = match &kind {
        RepositoryKind::Github => true,
        RepositoryKind::Local | RepositoryKind::None => false,
        RepositoryKind::Unknown(k) => {
            return Err(ErrorObject::invalid_param(
                "repository",
                format!("unknown repository kind `{k}`"),
            ));
        }
    };
    check_name(&name, github)?;
    if github && rg.gh.is_none() {
        return Err(ErrorObject::unsupported(GITHUB));
    }
    let public = match p.visibility.unwrap_or(RepositoryVisibility::Private) {
        RepositoryVisibility::Private => false,
        RepositoryVisibility::Public => true,
        RepositoryVisibility::Unknown(v) => {
            return Err(ErrorObject::invalid_param(
                "visibility",
                format!("unknown visibility `{v}`"),
            ));
        }
    };
    let target = directory.join(&name);
    let t = target.clone();
    let repo = owner.map_or_else(|| name.clone(), |o| format!("{o}/{name}"));
    blocking(move || -> Result<(), ErrorObject> {
        if t.symlink_metadata().is_ok() {
            return Err(ErrorObject::conflict(format!(
                "`{}` already exists",
                t.display()
            )));
        }
        let mut made = Made::default();
        made.dirs(&t)?;
        let r = match kind {
            RepositoryKind::Local => rg.init(&t),
            RepositoryKind::Github => rg
                .init(&t)
                .and_then(|()| rg.first_commit(&t))
                .and_then(|()| rg.github_create(&t, &repo, public)),
            _ => Ok(()),
        };
        r.map_err(|e| {
            made.undo(&t);
            e.to_error_object()
        })
    })
    .await??;
    add(ctx, &target, &name).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_removes_only_what_the_call_made_and_nothing_put_there_since() {
        let tmp = tempfile::tempdir().unwrap();
        // The projects directory did not exist: the call makes it.
        let code = tmp.path().join("code");
        let target = code.join("app");
        let mut made = Made::default();
        made.dirs(&target).unwrap();
        std::fs::write(target.join("half"), "x").unwrap();
        made.undo(&target);
        assert!(!code.exists(), "the directory the call made is gone");
        assert!(tmp.path().exists());

        // Another call put a project beside it meanwhile: that one stays.
        let mut made = Made::default();
        made.dirs(&target).unwrap();
        std::fs::create_dir(code.join("other")).unwrap();
        made.undo(&target);
        assert!(!target.exists());
        assert!(code.join("other").is_dir());

        // Nothing above the target was made by the call: only it goes.
        let mut made = Made::default();
        made.dirs(&target).unwrap();
        made.undo(&target);
        assert!(!target.exists());
        assert!(code.is_dir());
    }

    #[test]
    fn names() {
        for good in ["app", "my-app_2", "a.b", "Ünïcode"] {
            assert!(check_name(good, false).is_ok(), "{good}");
        }
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "-x",
            ".hidden",
            "a\nb",
            &"x".repeat(101),
        ] {
            assert!(check_name(bad, false).is_err(), "{bad}");
        }
        assert!(check_name("Ünïcode", true).is_err());
        assert!(check_name("a b", true).is_err());
        assert!(check_name("ok.name-1_2", true).is_ok());
    }
}
