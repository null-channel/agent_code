//! The order of the projects when there are machines: this server's. It
//! keeps one list of project ids, local and relayed ([`super::saved`]), and
//! writes `position` on every project from it. Projects not in the list
//! follow those that are, in `project/list` order.
//!
//! `project/reorder` takes ids from any computer, and still writes the
//! local store's positions for the local ones, so their order is kept when
//! the machines are gone.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ac_protocol::events::{EventPayload, ProjectChangeReason, ProjectChangedData};
use ac_protocol::model::Project;
use ac_protocol::{ErrorCode, ErrorObject, ProjectId};

use crate::server::Shared;
use crate::server::arrange::{list_order, listed};

/// Sorts `all` by `order`, then the rest in `project/list` order, and
/// writes each one's position.
pub(crate) fn arrange(mut all: Vec<Project>, order: &[ProjectId]) -> Vec<Project> {
    let idx: HashMap<&ProjectId, usize> = order.iter().enumerate().map(|(i, id)| (id, i)).collect();
    all.sort_by(|a, b| {
        let ka = idx.get(&a.id);
        let kb = idx.get(&b.id);
        (ka.is_none(), ka)
            .cmp(&(kb.is_none(), kb))
            .then_with(|| list_order(a, b))
    });
    for (i, p) in all.iter_mut().enumerate() {
        p.position = Some(u32::try_from(i).unwrap_or(u32::MAX));
    }
    all
}

/// Every machine's projects as last listed.
fn relayed(shared: &Shared) -> Vec<Project> {
    shared
        .relay
        .handles()
        .iter()
        .flat_map(|h| h.lock().projects.values().cloned().collect::<Vec<_>>())
        .collect()
}

/// `project/list` with machines: this server's projects and every
/// machine's, in this server's order.
pub(crate) async fn merged(shared: &Arc<Shared>) -> Result<Vec<Project>, ErrorObject> {
    let mut all = listed(shared).await?;
    all.extend(relayed(shared));
    Ok(arrange(all, &shared.relay.order()))
}

/// The position a project has in the merged order (it need not be listed
/// yet). `None` when the store cannot be read.
pub(crate) async fn position_of(shared: &Arc<Shared>, project: &Project) -> Option<u32> {
    let local = shared
        .db
        .rpc(|s| async move { s.projects().await })
        .await
        .ok()?;
    let mut all = local;
    all.retain(|p| !crate::questions::is_questions(&p.id));
    all.extend(relayed(shared));
    if !all.iter().any(|p| p.id == project.id) {
        all.push(project.clone());
    }
    arrange(all, &shared.relay.order())
        .into_iter()
        .find(|p| p.id == project.id)
        .and_then(|p| p.position)
}

/// `project/reorder` with machines.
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
    let before = merged(shared).await?;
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
    let was: HashMap<ProjectId, Option<u32>> =
        before.iter().map(|p| (p.id.clone(), p.position)).collect();
    let after = arrange(before, &order);
    let local: Vec<(ProjectId, u32)> = after
        .iter()
        .filter(|p| p.machine_id.is_none())
        .filter_map(|p| p.position.map(|n| (p.id.clone(), n)))
        .collect();
    if !local.is_empty() {
        shared
            .db
            .rpc(move |s| async move { s.set_project_positions(local).await })
            .await
            .map_err(|e| {
                if e.code == ErrorCode::NOT_FOUND {
                    ErrorObject::conflict("the projects changed meanwhile; try again")
                } else {
                    e
                }
            })?;
    }
    super::saved::save_order(&shared.db, order.clone()).await?;
    shared.relay.set_order(order);
    for p in &after {
        if was.get(&p.id).is_some_and(|old| *old != p.position) {
            shared
                .feed
                .publish(EventPayload::ProjectChanged(ProjectChangedData {
                    project: p.clone(),
                    removed: false,
                    reason: Some(ProjectChangeReason::Reordered),
                }));
        }
    }
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ac_protocol::{MachineId, Timestamp};

    fn p(name: &str, position: Option<u32>, machine: Option<&MachineId>) -> Project {
        Project {
            id: ProjectId::generate(),
            root: format!("/{name}"),
            name: name.into(),
            git: false,
            created_at: Timestamp::now(),
            trusted: false,
            local_config: false,
            archived: false,
            position,
            remote: None,
            machine_id: machine.cloned(),
        }
    }

    #[test]
    fn the_saved_order_first_then_the_rest_in_list_order() {
        let m = MachineId::generate();
        let a = p("a", Some(0), None);
        let b = p("b", None, Some(&m));
        let c = p("c", Some(1), None);
        let d = p("d", None, Some(&m));
        let order = vec![d.id.clone(), c.id.clone()];
        let got = arrange(vec![a.clone(), b.clone(), c.clone(), d.clone()], &order);
        let names: Vec<&str> = got.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["d", "c", "a", "b"]);
        let positions: Vec<Option<u32>> = got.iter().map(|p| p.position).collect();
        assert_eq!(positions, [Some(0), Some(1), Some(2), Some(3)]);
    }
}
