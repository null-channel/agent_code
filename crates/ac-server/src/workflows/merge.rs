//! A branch push can land on main long after the actor (or server) exits.
//! Keep only the pending pushes, invalidated by any newer session event.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use ac_protocol::model::Session;
use ac_protocol::{ErrorObject, SessionId};
use ac_store::SettingKey;
use serde::{Deserialize, Serialize};

use crate::actor::Command;
use crate::config::ArchiveAfterPush;
use crate::hub;
use crate::server::Shared;
use crate::services::remote::{blocking, remote_git};

#[derive(Deserialize, Serialize)]
struct Pending {
    seq: u64,
    branch: String,
    head: String,
    origin: String,
    // Explicit finish buttons are independent of the ordinary push rule.
    policy: Option<ArchiveAfterPush>,
}

type PendingMap = BTreeMap<SessionId, Pending>;
const PENDING: SettingKey<PendingMap> = SettingKey::new("workflows.pending_merges");

async fn load(shared: &Shared) -> Result<PendingMap, ErrorObject> {
    Ok(shared
        .db
        .rpc(|s| async move { s.setting(PENDING).await })
        .await?
        .unwrap_or_default())
}

async fn update(shared: &Shared, change: impl FnOnce(&mut PendingMap)) -> Result<(), ErrorObject> {
    let _guard = shared.feed.hooks.merges.lock().await;
    let mut map = load(shared).await?;
    change(&mut map);
    shared
        .db
        .rpc(move |s| async move { s.set_setting(PENDING, map).await })
        .await
}

pub(crate) async fn track(
    shared: &Shared,
    session: &Session,
    branch: &str,
    policy: Option<ArchiveAfterPush>,
) {
    let (Some(git), Some(path)) = (remote_git(shared), session.workspace.path()) else {
        return;
    };
    let path = path.to_owned();
    let name = branch.to_owned();
    let result = blocking(move || {
        let dir = Path::new(&path);
        let head = git.pending_main(dir, &name).ok()??;
        let origin = git.origin(dir).ok()??;
        Some((head, origin.key))
    })
    .await;
    let Ok(Some((head, origin))) = result else {
        return;
    };
    let pending = Pending {
        seq: session.last_seq,
        branch: branch.to_owned(),
        head,
        origin,
        policy,
    };
    if let Err(e) = update(shared, |map| {
        map.insert(session.id.clone(), pending);
    })
    .await
    {
        tracing::warn!(session = %session.id, error = %e.message, "could not track branch for archiving");
    }
}

/// Only hold the settings lock for read-modify-write, never across Git or
/// actor calls. A concurrent push gets its own sequence and must survive.
pub(crate) async fn check(shared: &Arc<Shared>) -> Result<(), ErrorObject> {
    let Some(git) = remote_git(shared) else {
        return Ok(());
    };
    let mut done = BTreeMap::new();
    for (sid, pending) in load(shared).await? {
        let id = sid.clone();
        let current = shared
            .db
            .rpc(move |s| async move { s.session(id).await })
            .await?;
        if let Some(session) = current
            && !session.archived
            && session.last_seq == pending.seq
            && let Some(path) = session.workspace.path()
            && pending
                .policy
                .is_none_or(|rule| rule == shared.feed.hooks.archive_rule())
        {
            let path = path.to_owned();
            let git = git.clone();
            let merged = blocking(move || {
                git.merged_into_main(
                    Path::new(&path),
                    &pending.branch,
                    &pending.head,
                    &pending.origin,
                )
            })
            .await?;
            if !matches!(merged, Ok(true)) {
                continue;
            }
            if let Err(e) = hub::call(shared, &sid, |reply| Command::WorkflowArchive {
                seq: pending.seq,
                reply,
            })
            .await
            {
                tracing::debug!(session = %sid, error = %e.message, "skipping merge archive");
                continue;
            }
        }
        done.insert(sid, pending.seq);
    }
    if !done.is_empty() {
        update(shared, |map| {
            map.retain(|id, p| done.get(id) != Some(&p.seq))
        })
        .await?;
    }
    Ok(())
}
