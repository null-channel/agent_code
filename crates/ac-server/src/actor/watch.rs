//! A turn that changes its project's own configuration (see
//! [`crate::server::trust`]): the baseline taken as a turn starts, and the
//! comparison as it ends, which suspends the project's trust and returns
//! the notice for the session.

use std::sync::Arc;

use ac_protocol::ProjectId;
use ac_protocol::model::{NoticeCode, NoticeItem, NoticeLevel};

use super::Actor;
use crate::server::Shared;
use crate::server::session_agent::{current_project, how_to_trust};
use crate::server::trust::{Baseline, WatchGuard, set_trust};

impl Actor {
    /// Records the project's configuration as a turn starts, and whether
    /// the project is trusted now.
    pub(super) async fn watch_config(&mut self) -> WatchGuard {
        let projects = &self.shared.projects;
        let digest = projects.digest(&self.project.root).await;
        let trusted = match current_project(&self.shared, &self.project.id).await {
            Ok(p) => p.trusted,
            Err(_) => self.project.trusted,
        };
        projects
            .watch()
            .start(&self.project.id, &self.sid, Baseline { digest, trusted })
    }

    /// Compares the project's configuration with what the turn started
    /// with. When a turn that ran while the project was trusted saw it
    /// change, suspends trust and returns the notice for the session.
    pub(super) async fn settle_config(&mut self, guard: Option<WatchGuard>) -> Option<NoticeItem> {
        let baseline = guard?.finish()?;
        if !baseline.trusted {
            return None;
        }
        let now = self.shared.projects.digest(&self.project.root).await;
        if now == baseline.digest {
            return None;
        }
        tracing::warn!(
            session = %self.sid,
            project = %self.project.id,
            "a turn changed the project's own configuration; suspending its trust"
        );
        match set_trust(&self.shared, &self.project.id, false).await {
            Ok(p) => self.project.trusted = p.trusted,
            Err(e) => tracing::warn!(error = %e.message, "suspending a project's trust failed"),
        }
        Some(NoticeItem {
            level: NoticeLevel::Warning,
            code: NoticeCode::Other,
            text: format!(
                "This turn changed project `{name}`'s own agent configuration (.agentcode/), \
                 so the project is no longer trusted and the changed files are not loaded. To \
                 use them, {how}.",
                name = self.project.name,
                how = how_to_trust(&self.project),
            ),
        })
    }
}

/// A turn found still running after the process (or its actor) died: no
/// baseline survived to compare with, so the turn may have changed the
/// project's own configuration unseen (an agent can stop the server to
/// try exactly that). When the project is trusted, trust is suspended and
/// the notice for the turn returned; otherwise `None`.
pub(super) async fn suspend_after_lost_turn(
    shared: &Arc<Shared>,
    project: &ProjectId,
) -> Option<NoticeItem> {
    let p = current_project(shared, project).await.ok()?;
    if !p.trusted {
        return None;
    }
    tracing::warn!(
        project = %p.id,
        "a turn in a trusted project ended without a check of its own configuration; \
         suspending its trust"
    );
    if let Err(e) = set_trust(shared, &p.id, false).await {
        tracing::warn!(error = %e.message, "suspending a project's trust failed");
    }
    Some(NoticeItem {
        level: NoticeLevel::Warning,
        code: NoticeCode::Other,
        text: format!(
            "This turn was cut off (the server or its session stopped) before agentcode could \
             check whether it changed project `{name}`'s own agent configuration (.agentcode/), \
             so the project is no longer trusted. To use its agents again, {how}.",
            name = p.name,
            how = how_to_trust(&p),
        ),
    })
}
