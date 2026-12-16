//! A turn that changes its project's own configuration (see
//! [`crate::server::trust`]): the baseline taken as a turn starts, and the
//! comparison as it ends, which suspends the project's trust and returns
//! the notice for the session; the notice for a change made between turns;
//! and the check of a turn that was cut off.

use std::sync::Arc;

use ac_protocol::events::ProjectChangeReason;
use ac_protocol::model::{NoticeCode, NoticeItem, NoticeLevel, Project};
use ac_protocol::{ProjectId, SessionId};

use super::Actor;
use crate::config::ConfigDigest;
use crate::server::Shared;
use crate::server::session_agent::{current_project, how_to_trust};
use crate::server::trust::{Baseline, WatchGuard, set_trust};

/// The notice for a change to a trusted project's configuration made
/// between two turns of a session.
fn changed_between_turns(project: &Project) -> NoticeItem {
    NoticeItem {
        level: NoticeLevel::Warning,
        code: NoticeCode::Other,
        text: format!(
            "Project `{name}`'s own agent configuration (.agentcode/) changed since this \
             session's previous turn. The project is trusted, so it is loaded as it is now. To \
             see what it defines now, run `agentcode projects config {root}` (project/config); \
             to stop loading it, `agentcode projects untrust {root}`.",
            name = project.name,
            root = project.root,
        ),
    }
}

impl Actor {
    /// Records the project's configuration as a turn starts, and whether
    /// the project is trusted now. Also returns the notice for a change
    /// made since the session's previous turn ended, when the project is
    /// trusted.
    pub(super) async fn watch_config(&mut self) -> (Option<WatchGuard>, Option<NoticeItem>) {
        if crate::questions::is_questions(&self.project.id) {
            return (None, None);
        }
        let projects = &self.shared.projects;
        let digest = projects.digest(&self.project.root).await;
        let trusted = match current_project(&self.shared, &self.project.id).await {
            Ok(p) => p.trusted,
            Err(_) => self.project.trusted,
        };
        let watch = projects.watch();
        let notice = (trusted
            && watch
                .last_settled(&self.project.id, &self.sid)
                .is_some_and(|d| d != digest))
        .then(|| changed_between_turns(&self.project));
        if notice.is_some() {
            tracing::info!(
                session = %self.sid,
                project = %self.project.id,
                "the project's own configuration changed between turns"
            );
        }
        if let Err(e) = self
            .shared
            .turn_digests
            .record(&self.shared.db, &self.sid, &digest)
            .await
        {
            tracing::warn!(error = %e.message, "recording a turn's configuration digest failed");
        }
        let guard = watch.start(&self.project.id, &self.sid, Baseline { digest, trusted });
        (Some(guard), notice)
    }

    /// Forgets the stored digest of this session's turn (its check is done).
    pub(super) async fn forget_turn_digest(&mut self) {
        if let Err(e) = self
            .shared
            .turn_digests
            .forget(&self.shared.db, &self.sid)
            .await
        {
            tracing::warn!(error = %e.message, "forgetting a turn's configuration digest failed");
        }
    }

    /// Records the project's configuration as this session is created or
    /// first loaded, for the notice of a change made before its next turn.
    /// A session loaded again after a restart compares with the digest
    /// stored as its last turn ended, so a change made while the server was
    /// stopped is not silent; one with nothing stored (created now, or
    /// before digests were stored) starts from the files as they are.
    pub(super) async fn settle_config_baseline(&mut self) {
        if crate::questions::is_questions(&self.project.id) {
            return;
        }
        let watch = self.shared.projects.watch();
        if watch.last_settled(&self.project.id, &self.sid).is_some() {
            return;
        }
        let stored = match self
            .shared
            .turn_digests
            .settled(&self.shared.db, &self.project.id, &self.sid)
            .await
        {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(error = %e.message, "reading a session's configuration digest failed");
                None
            }
        };
        let digest = match stored {
            Some(d) => d,
            None => {
                let now = self.shared.projects.digest(&self.project.root).await;
                store_settled(&self.shared, &self.project.id, &self.sid, &now).await;
                now
            }
        };
        watch.settled_if_unknown(&self.project.id, &self.sid, digest);
    }

    /// Compares the project's configuration with what the turn started
    /// with. When a turn that ran while the project was trusted saw it
    /// change, suspends trust and returns the notice for the session.
    pub(super) async fn settle_config(&mut self, guard: Option<WatchGuard>) -> Option<NoticeItem> {
        if crate::questions::is_questions(&self.project.id) {
            return None;
        }
        let baseline = guard.and_then(WatchGuard::finish);
        let now = self.shared.projects.digest(&self.project.root).await;
        self.shared
            .projects
            .watch()
            .settled(&self.project.id, &self.sid, now);
        store_settled(&self.shared, &self.project.id, &self.sid, &now).await;
        self.forget_turn_digest().await;
        let baseline = baseline?;
        if !baseline.trusted || now == baseline.digest {
            return None;
        }
        tracing::warn!(
            session = %self.sid,
            project = %self.project.id,
            "a turn changed the project's own configuration; suspending its trust"
        );
        let suspended = set_trust(
            &self.shared,
            &self.project.id,
            false,
            ProjectChangeReason::Suspended,
            None,
        )
        .await;
        match suspended {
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

/// Stores a session's digest between turns (see
/// [`crate::server::turn_digests`]); a failure is logged.
pub(crate) async fn store_settled(
    shared: &Arc<Shared>,
    project: &ProjectId,
    session: &SessionId,
    digest: &ConfigDigest,
) {
    if let Err(e) = shared
        .turn_digests
        .settle(&shared.db, project, session, digest)
        .await
    {
        tracing::warn!(error = %e.message, "storing a session's configuration digest failed");
    }
}

/// A turn found still running after the process (or its actor) died: it
/// could not compare its project's own configuration as it ended (an agent
/// can stop the server to try exactly that). When the project is trusted,
/// the files are compared with the digest stored as the turn started: the
/// same files (an honest crash) change nothing; different files, or no
/// stored digest, suspend trust, and the notice for the turn is returned.
/// `None` when trust stays.
pub(super) async fn suspend_after_lost_turn(
    shared: &Arc<Shared>,
    project: &ProjectId,
    session: &SessionId,
) -> Option<NoticeItem> {
    if crate::questions::is_questions(project) {
        return None;
    }
    let stored = match shared.turn_digests.get(&shared.db, session).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e.message, "reading a turn's configuration digest failed");
            None
        }
    };
    if let Err(e) = shared.turn_digests.forget(&shared.db, session).await {
        tracing::warn!(error = %e.message, "forgetting a turn's configuration digest failed");
    }
    let p = current_project(shared, project).await.ok()?;
    let now = shared.projects.digest(&p.root).await;
    shared.projects.watch().settled(&p.id, session, now);
    store_settled(shared, &p.id, session, &now).await;
    if !p.trusted {
        return None;
    }
    let (reason, what) = match stored {
        Some(d) if d == now => return None,
        Some(_) => (
            ProjectChangeReason::Suspended,
            "This turn was cut off (the server or its session stopped), and the project's own \
             agent configuration (.agentcode/) is not what it was when the turn started",
        ),
        None => (
            ProjectChangeReason::SuspendedUnchecked,
            "This turn was cut off (the server or its session stopped) before agentcode could \
             check whether it changed the project's own agent configuration (.agentcode/)",
        ),
    };
    tracing::warn!(
        project = %p.id,
        reason = %reason,
        "a turn in a trusted project ended without a check of its own configuration; \
         suspending its trust"
    );
    if let Err(e) = set_trust(shared, &p.id, false, reason, None).await {
        tracing::warn!(error = %e.message, "suspending a project's trust failed");
    }
    Some(NoticeItem {
        level: NoticeLevel::Warning,
        code: NoticeCode::Other,
        text: format!(
            "{what}, so project `{name}` is no longer trusted. To use its agents again, {how}.",
            name = p.name,
            how = how_to_trust(&p),
        ),
    })
}
