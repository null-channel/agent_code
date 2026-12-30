//! `project/*`: list, add, remove, update (archive), reorder, browse, trust
//! and the preview of what trusting loads (`project/config`).
//!
//! Every project returned carries `local_config`, worked out from its root
//! when answering. Only `project/trust` changes the `trusted` flag:
//! `project/add` stores a new project untrusted (the store enforces it) and
//! returns an existing one as it is, unarchived. The order and the archived
//! flag are [`crate::server::arrange`]'s; browsing is
//! [`crate::server::browse`]'s.

use std::path::Path;

use ac_protocol::events::{EventPayload, ProjectChangeReason, ProjectChangedData};
use ac_protocol::methods::{
    ProjectAddParams, ProjectAddResult, ProjectBrowseParams, ProjectConfigParams,
    ProjectListResult, ProjectRemoveParams, ProjectRemoveResult, ProjectReorderParams,
    ProjectReorderResult, ProjectTrustParams, ProjectTrustResult, ProjectUpdateParams,
    ProjectUpdateResult,
};
use ac_protocol::model::Project;
use ac_protocol::{ErrorObject, ProjectId};

use super::{Ctx, Reply, ok};
use crate::config::{digest_from_hex, digest_hex};
use crate::server::projects::one_with_local_config;
use crate::server::session_agent::settled_project;
use crate::server::{arrange, browse};

pub(super) async fn project_list(ctx: &mut Ctx<'_>) -> Result<Reply, ErrorObject> {
    if ctx.shared.relay.is_active() {
        let projects = crate::relay::order::merged(ctx.shared).await?;
        return ok(ProjectListResult { projects });
    }
    let projects = arrange::listed(ctx.shared).await?;
    ok(ProjectListResult { projects })
}

/// `project/update`: only the archived flag, for now.
pub(super) async fn project_update(
    ctx: &mut Ctx<'_>,
    p: ProjectUpdateParams,
) -> Result<Reply, ErrorObject> {
    crate::questions::require_workspace(&p.project_id)?;
    let project = match p.archived {
        Some(archived) => arrange::set_archived(ctx.shared, &p.project_id, archived).await?,
        None => {
            let id = p.project_id.clone();
            let project = ctx
                .shared
                .db
                .rpc(move |s| async move { s.project(id).await })
                .await?
                .ok_or_else(|| ErrorObject::not_found(p.project_id.as_str()))?;
            one_with_local_config(project).await
        }
    };
    ok(ProjectUpdateResult { project })
}

pub(super) async fn project_reorder(
    ctx: &mut Ctx<'_>,
    p: ProjectReorderParams,
) -> Result<Reply, ErrorObject> {
    if ctx.shared.relay.is_active() {
        let projects = crate::relay::order::reorder(ctx.shared, &p.project_ids).await?;
        return ok(ProjectReorderResult { projects });
    }
    let projects = arrange::reorder(ctx.shared, &p.project_ids).await?;
    ok(ProjectReorderResult { projects })
}

pub(super) async fn project_browse(
    ctx: &mut Ctx<'_>,
    p: ProjectBrowseParams,
) -> Result<Reply, ErrorObject> {
    ok(browse::browse(ctx.shared, p).await?)
}

fn publish(ctx: &Ctx<'_>, project: &Project, removed: bool) {
    let reason = if removed {
        ProjectChangeReason::Removed
    } else {
        ProjectChangeReason::Added
    };
    ctx.shared
        .feed
        .publish(EventPayload::ProjectChanged(ProjectChangedData {
            project: project.clone(),
            removed,
            reason: Some(reason),
        }));
}

pub(super) async fn project_add(
    ctx: &mut Ctx<'_>,
    p: ProjectAddParams,
) -> Result<Reply, ErrorObject> {
    // `~` and `~/...` are the server's user's home; anything else goes to
    // the workspace service as typed, which refuses a relative path.
    let typed = if p.root.starts_with('~') {
        browse::expand_tilde(&p.root, ctx.shared.config.home_dir.as_deref())
            .map_err(|e| e.to_error("root", &p.root))?
    } else {
        p.root.clone()
    };
    let facts = ctx
        .shared
        .services
        .workspace
        .inspect_project(&typed)
        .await
        .map_err(|e| match e {
            crate::services::WorkspaceError::NotFound(_)
            | crate::services::WorkspaceError::InvalidPath { .. } => ErrorObject::invalid_param(
                "root",
                format!(
                    "`{}` is not a directory given by an absolute path or one beginning with `~/`",
                    p.root
                ),
            ),
            other => other.to_error_object(),
        })?;
    let root = facts.root.clone();
    let existing = ctx
        .shared
        .db
        .rpc(move |s| async move { s.project_by_root(root).await })
        .await?;
    if let Some(project) = existing {
        // Adding an archived project's root brings it back.
        let project = arrange::unarchive_on_use(ctx.shared, project).await?;
        let project = one_with_local_config(project).await;
        return ok(ProjectAddResult { project });
    }
    let name = p.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
        Path::new(&facts.root)
            .file_name()
            .map_or_else(|| facts.root.clone(), |n| n.to_string_lossy().into_owned())
    });
    let project = Project {
        id: ProjectId::generate(),
        root: facts.root,
        name,
        git: facts.git,
        created_at: ctx.shared.now(),
        // A new project is untrusted; only `project/trust` changes that.
        trusted: false,
        local_config: false,
        // A new project starts unarchived and unplaced (the store ignores
        // both on insert).
        archived: false,
        position: None,
        remote: None,
        machine_id: None,
    };
    let stored = project.clone();
    ctx.shared
        .db
        .rpc(move |s| async move { s.insert_project(stored).await })
        .await?;
    let project = one_with_local_config(project).await;
    publish(ctx, &project, false);
    ok(ProjectAddResult { project })
}

pub(super) async fn project_remove(
    ctx: &mut Ctx<'_>,
    p: ProjectRemoveParams,
) -> Result<Reply, ErrorObject> {
    crate::questions::require_workspace(&p.project_id)?;
    // Startup rejects orphan policies. Serialize removal with sandbox edits.
    let _guard = ctx.shared.config_edit.lock().await;
    if ctx.shared.config.workflow_editor {
        super::project_sandbox::check_removal(ctx, &p.project_id).await?;
    }
    let id = p.project_id.clone();
    let removed = ctx
        .shared
        .db
        .rpc(move |s| async move { s.remove_project(id).await })
        .await?
        .ok_or_else(|| ErrorObject::not_found(p.project_id.as_str()))?;
    ctx.shared.projects.forget(&removed.id);
    let removed = one_with_local_config(removed).await;
    publish(ctx, &removed, true);
    ok(ProjectRemoveResult {})
}

/// `project/trust`: the only way a person changes the flag (a turn that
/// changes the project's own configuration clears it, see
/// [`crate::server::trust`]). With `digest`, trusts only while the files
/// are still what `project/config` showed.
pub(super) async fn project_trust(
    ctx: &mut Ctx<'_>,
    p: ProjectTrustParams,
) -> Result<Reply, ErrorObject> {
    crate::questions::require_workspace(&p.project_id)?;
    let expect = match p.digest.as_deref().filter(|_| p.trusted) {
        None => None,
        Some(h) => Some(digest_from_hex(h).ok_or_else(|| {
            ErrorObject::invalid_param("digest", "not a digest that project/config returned")
        })?),
    };
    // Start-up repair settles the project's trust first.
    ctx.shared.projects.wait_repaired(&p.project_id).await;
    let reason = if p.trusted {
        ProjectChangeReason::Trusted
    } else {
        ProjectChangeReason::Untrusted
    };
    let project =
        crate::server::trust::set_trust(ctx.shared, &p.project_id, p.trusted, reason, expect)
            .await?;
    ok(ProjectTrustResult { project })
}

/// `project/config`: reads and parses the project's files and nothing
/// else, with the digest of exactly what it read.
pub(super) async fn project_config(
    ctx: &mut Ctx<'_>,
    p: ProjectConfigParams,
) -> Result<Reply, ErrorObject> {
    crate::questions::require_workspace(&p.project_id)?;
    let project = settled_project(ctx.shared, &p.project_id)
        .await?
        .ok_or_else(|| ErrorObject::not_found(p.project_id.as_str()))?;
    let (read, digest) = ctx
        .shared
        .projects
        .read_with_digest(&ctx.shared.agents, &project.root)
        .await
        .ok_or_else(|| {
            ErrorObject::conflict(
                "the project's own configuration kept changing while it was read; try again",
            )
        })?;
    let mut result = super::project_preview::preview(ctx.shared, &project, read);
    result.digest = Some(digest_hex(&digest));
    ok(result)
}
