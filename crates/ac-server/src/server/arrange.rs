//! The order of the projects and their archived flag: `project/list`'s
//! order, `project/update`, `project/reorder`, and unarchiving a project
//! when it is used again (`project/add` of its root, `session/create` in
//! it).
//!
//! Changes take [`Shared::arrange`] so two of them never interleave a read
//! and a write: each publishes `project.changed` only for what it really
//! changed.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ac_protocol::events::{EventPayload, ProjectChangeReason, ProjectChangedData};
use ac_protocol::model::Project;
use ac_protocol::{ErrorCode, ErrorObject, ProjectId};

use super::Shared;
use super::projects::{one_with_local_config, with_local_config};

/// `project/list` order: by position, lowest first, then those without a
/// position by name, ties by id.
pub(crate) fn list_order(a: &Project, b: &Project) -> Ordering {
    let key = |p: &Project| (p.position.is_none(), p.position);
    key(a)
        .cmp(&key(b))
        .then_with(|| a.name.cmp(&b.name))
        .then_with(|| a.id.cmp(&b.id))
}

/// Every project, in [`list_order`], with `local_config` worked out.
pub(crate) async fn listed(shared: &Arc<Shared>) -> Result<Vec<Project>, ErrorObject> {
    let mut projects = shared.db.rpc(|s| async move { s.projects().await }).await?;
    projects.retain(|p| !crate::questions::is_questions(&p.id));
    let mut projects = with_local_config(projects).await;
    projects.sort_by(list_order);
    Ok(projects)
}

fn publish(shared: &Shared, project: &Project, reason: ProjectChangeReason) {
    shared
        .feed
        .publish(EventPayload::ProjectChanged(ProjectChangedData {
            project: project.clone(),
            removed: false,
            reason: Some(reason),
        }));
}

/// Sets a project's archived flag. Unknown is `not_found`; the value it
/// already has changes nothing and announces nothing; a change publishes
/// `project.changed` with reason `updated`.
pub(crate) async fn set_archived(
    shared: &Arc<Shared>,
    id: &ProjectId,
    archived: bool,
) -> Result<Project, ErrorObject> {
    let _turn = crate::probes::profile_async_lock!(ARRANGE, shared.arrange);
    let pid = id.clone();
    let before = shared
        .db
        .rpc(move |s| async move { s.project(pid).await })
        .await?
        .ok_or_else(|| ErrorObject::not_found(id.as_str()))?;
    if before.archived == archived {
        return Ok(one_with_local_config(before).await);
    }
    let pid = id.clone();
    let after = shared
        .db
        .rpc(move |s| async move { s.set_project_archived(pid, archived).await })
        .await?;
    let project = one_with_local_config(after).await;
    tracing::info!(project = %project.id, archived, "project archived flag changed");
    publish(shared, &project, ProjectChangeReason::Updated);
    Ok(project)
}

/// Unarchives a project that is being used again, when it is archived.
pub(crate) async fn unarchive_on_use(
    shared: &Arc<Shared>,
    project: Project,
) -> Result<Project, ErrorObject> {
    if !project.archived {
        return Ok(project);
    }
    set_archived(shared, &project.id, false).await
}

/// `project/reorder`: `ids` take positions 0, 1, 2…; every other project
/// follows in the order it had and gets a position too. An unknown or
/// repeated id is `invalid_params` and nothing changes. Returns every
/// project in the new order; each whose position changed is announced
/// with reason `reordered`.
pub(crate) async fn reorder(
    shared: &Arc<Shared>,
    ids: &[ProjectId],
) -> Result<Vec<Project>, ErrorObject> {
    let mut seen = HashSet::new();
    if let Some(twice) = ids.iter().find(|id| !seen.insert(*id)) {
        return Err(ErrorObject::invalid_param(
            "project_ids",
            format!("`{twice}` is listed more than once"),
        ));
    }
    let _turn = crate::probes::profile_async_lock!(ARRANGE, shared.arrange);
    let before = listed(shared).await?;
    let known: HashSet<&ProjectId> = before.iter().map(|p| &p.id).collect();
    if let Some(unknown) = ids.iter().find(|id| !known.contains(id)) {
        return Err(ErrorObject::invalid_param(
            "project_ids",
            format!("no project `{unknown}`"),
        ));
    }
    let order: Vec<ProjectId> = ids
        .iter()
        .cloned()
        .chain(
            before
                .iter()
                .map(|p| p.id.clone())
                .filter(|id| !seen.contains(id)),
        )
        .collect();
    let positions: Vec<(ProjectId, u32)> = order
        .into_iter()
        .enumerate()
        .map(|(i, id)| (id, u32::try_from(i).unwrap_or(u32::MAX)))
        .collect();
    let after = shared
        .db
        .rpc(move |s| async move { s.set_project_positions(positions).await })
        .await
        .map_err(|e| {
            if e.code == ErrorCode::NOT_FOUND {
                // Removed between the read and the write; nothing changed.
                ErrorObject::conflict("the projects changed meanwhile; try again")
            } else {
                e
            }
        })?;
    let was: HashMap<ProjectId, Option<u32>> =
        before.into_iter().map(|p| (p.id, p.position)).collect();
    let after = after
        .into_iter()
        .filter(|p| !crate::questions::is_questions(&p.id))
        .collect();
    let mut after = with_local_config(after).await;
    after.sort_by(list_order);
    for p in &after {
        if was.get(&p.id).is_some_and(|old| *old != p.position) {
            publish(shared, p, ProjectChangeReason::Reordered);
        }
    }
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ac_protocol::Timestamp;

    fn p(id: &ProjectId, name: &str, position: Option<u32>) -> Project {
        Project {
            id: id.clone(),
            root: format!("/{id}"),
            name: name.into(),
            git: false,
            created_at: Timestamp::now(),
            trusted: false,
            local_config: false,
            archived: false,
            position,
            remote: None,
            machine_id: None,
        }
    }

    #[test]
    fn placed_first_then_by_name_then_by_id() {
        let mut ids: Vec<ProjectId> = (0..5).map(|_| ProjectId::generate()).collect();
        ids.sort();
        let mut v = [
            p(&ids[3], "b", None),
            p(&ids[2], "a", None),
            p(&ids[1], "a", None),
            p(&ids[0], "z", Some(1)),
            p(&ids[4], "y", Some(0)),
        ];
        v.sort_by(list_order);
        let got: Vec<&ProjectId> = v.iter().map(|p| &p.id).collect();
        assert_eq!(got, [&ids[4], &ids[0], &ids[1], &ids[2], &ids[3]]);
    }
}
