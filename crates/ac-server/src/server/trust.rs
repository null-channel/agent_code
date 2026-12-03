//! Changing a project's trust, and noticing a turn that changes the
//! project's own configuration.
//!
//! An agent working in a trusted project's root can write `.agentcode/`
//! (a new agent, a new command), which the server would load on the next
//! open: the agent would have widened its own permissions. The native agent
//! asks before writing there; other harnesses write files by themselves.
//! So every turn records a digest of the project's own configuration
//! ([`crate::config::project_config_digest`]) when it starts and compares
//! when it ends, however it ends (completed, interrupted, the driver dying,
//! the server stopping). A turn that ran while the project was trusted and
//! saw the files change suspends the project's trust: the flag is cleared,
//! `project.changed` is published, and the session gets a notice saying
//! why and how to trust the project again.
//!
//! While such a turn runs, a change is also caught when the project's
//! agents are worked out ([`crate::server::projects::ProjectAgents::view`]):
//! the changed files are not loaded, even before the turn ends.
//!
//! Overlapping turns: each running turn has its own baseline. Any change
//! made while turns of several sessions run is seen by each of them (the
//! server cannot tell which harness wrote the file): each such turn that
//! ran while the project was trusted gets the notice when it ends, and the
//! first to end suspends trust. Trusting the project again while turns run
//! makes the files as they are then the baseline of every running turn in
//! the project, so the turns that saw the earlier change do not suspend
//! trust again for it.
//!
//! Between turns: the server cannot tell a person's edit from an agent's
//! leftover background process, so a change made between turns is loaded
//! and trust stays. It is not silent: each session remembers the digest as
//! its last turn ended (or as it was created, or as the project was last
//! trusted), and a turn that starts in a trusted project whose files differ
//! from that gets a notice saying so and how to see what they define now.
//! That digest is also stored ([`super::turn_digests`]), so a change made
//! while the server was stopped gets the notice too.
//!
//! The digest a turn started with is also kept in the store
//! ([`super::turn_digests`]), so that after a crash repair can tell whether
//! an interrupted turn changed the files.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use ac_protocol::events::{EventPayload, ProjectChangeReason, ProjectChangedData};
use ac_protocol::model::Project;
use ac_protocol::{ErrorObject, ProjectId, SessionId};

use super::Shared;
use super::projects::one_with_local_config;
use crate::config::ConfigDigest;

/// The message of `project/trust`'s `conflict` when the files no longer
/// match the digest the person previewed.
pub(crate) const CHANGED_SINCE_PREVIEW: &str = "not trusted: the project's own configuration \
     (.agentcode/) changed since it was previewed; read it again with project/config and trust \
     what that shows";

/// A running turn's view of its project's configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Baseline {
    /// The files as the turn started (or as they were last trusted).
    pub digest: ConfigDigest,
    /// The project was trusted at some point while the turn ran.
    pub trusted: bool,
}

type Turns = HashMap<ProjectId, HashMap<SessionId, Baseline>>;
type Between = HashMap<ProjectId, HashMap<SessionId, ConfigDigest>>;

/// The baselines of the running turns, by project and session.
#[derive(Clone, Default)]
pub(crate) struct ConfigWatch {
    turns: Arc<Mutex<Turns>>,
    /// Each session's digest as its last turn ended (see the module
    /// documentation). Also stored; after a restart a session starts from
    /// the stored digest as it is first loaded.
    between: Arc<Mutex<Between>>,
}

impl ConfigWatch {
    fn lock(&self) -> std::sync::MutexGuard<'_, Turns> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_between(&self) -> std::sync::MutexGuard<'_, Between> {
        self.between.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the digest of `session`'s project as its last turn ended
    /// (or as it was created).
    pub(crate) fn settled(&self, project: &ProjectId, session: &SessionId, digest: ConfigDigest) {
        self.lock_between()
            .entry(project.clone())
            .or_default()
            .insert(session.clone(), digest);
    }

    /// Like [`Self::settled`], only when nothing is recorded yet.
    pub(crate) fn settled_if_unknown(
        &self,
        project: &ProjectId,
        session: &SessionId,
        digest: ConfigDigest,
    ) {
        self.lock_between()
            .entry(project.clone())
            .or_default()
            .entry(session.clone())
            .or_insert(digest);
    }

    /// The digest recorded for `session` by [`Self::settled`].
    pub(crate) fn last_settled(
        &self,
        project: &ProjectId,
        session: &SessionId,
    ) -> Option<ConfigDigest> {
        self.lock_between()
            .get(project)
            .and_then(|of| of.get(session))
            .copied()
    }

    /// Forgets a deleted session.
    pub(crate) fn forget_session(&self, project: &ProjectId, session: &SessionId) {
        let mut between = self.lock_between();
        if let Some(of) = between.get_mut(project) {
            of.remove(session);
            if of.is_empty() {
                between.remove(project);
            }
        }
    }

    /// Records a turn starting; the guard forgets it when dropped.
    pub(crate) fn start(
        &self,
        project: &ProjectId,
        session: &SessionId,
        baseline: Baseline,
    ) -> WatchGuard {
        self.lock()
            .entry(project.clone())
            .or_default()
            .insert(session.clone(), baseline);
        WatchGuard {
            watch: self.clone(),
            project: project.clone(),
            session: session.clone(),
            done: false,
        }
    }

    fn end(&self, project: &ProjectId, session: &SessionId) -> Option<Baseline> {
        let mut turns = self.lock();
        let of = turns.get_mut(project)?;
        let b = of.remove(session);
        if of.is_empty() {
            turns.remove(project);
        }
        b
    }

    /// The project was trusted with its files as `digest`: that is now the
    /// baseline of every turn running in it, and what every session in it
    /// compares with between turns. Returns the sessions with a turn
    /// running.
    pub(crate) fn rebase(&self, project: &ProjectId, digest: ConfigDigest) -> Vec<SessionId> {
        if let Some(of) = self.lock_between().get_mut(project) {
            for d in of.values_mut() {
                *d = digest;
            }
        }
        let mut running = Vec::new();
        if let Some(of) = self.lock().get_mut(project) {
            for (sid, b) in of.iter_mut() {
                *b = Baseline {
                    digest,
                    trusted: true,
                };
                running.push(sid.clone());
            }
        }
        running
    }

    /// True when a turn is running in the project.
    pub(crate) fn watching(&self, project: &ProjectId) -> bool {
        self.lock().contains_key(project)
    }

    /// True when the files, now `digest`, differ from what a turn that ran
    /// while the project was trusted started with.
    pub(crate) fn changed_under_turn(&self, project: &ProjectId, digest: &ConfigDigest) -> bool {
        self.lock()
            .get(project)
            .is_some_and(|of| of.values().any(|b| b.trusted && b.digest != *digest))
    }
}

/// A running turn's registration; dropping it forgets the turn.
pub(crate) struct WatchGuard {
    watch: ConfigWatch,
    project: ProjectId,
    session: SessionId,
    done: bool,
}

impl WatchGuard {
    /// Ends the turn's watch, returning its baseline.
    pub(crate) fn finish(mut self) -> Option<Baseline> {
        self.done = true;
        self.watch.end(&self.project, &self.session)
    }
}

impl Drop for WatchGuard {
    fn drop(&mut self) {
        if !self.done {
            self.watch.end(&self.project, &self.session);
        }
    }
}

/// Sets or clears a project's trust: stores it, forgets the agents made
/// for it when cleared, makes the files as they are the baseline of the
/// turns running in it when set, and publishes `project.changed` with
/// `reason` when the flag changed. Returns the project as it is now, with
/// `local_config`.
///
/// `expect`, when trusting: the digest of what the person previewed. When
/// the files no longer match it, nothing changes and the answer is
/// `conflict` ([`CHANGED_SINCE_PREVIEW`]); when they do, it becomes the
/// baseline, so a change slipping in after the check still counts as one.
pub(crate) async fn set_trust(
    shared: &Arc<Shared>,
    id: &ProjectId,
    trusted: bool,
    reason: ProjectChangeReason,
    expect: Option<ConfigDigest>,
) -> Result<Project, ErrorObject> {
    let pid = id.clone();
    let before = shared
        .db
        .rpc(move |s| async move { s.project(pid).await })
        .await?
        .ok_or_else(|| ErrorObject::not_found(id.as_str()))?;
    let approved = match expect.filter(|_| trusted) {
        Some(want) => {
            if shared.projects.digest(&before.root).await != want {
                return Err(ErrorObject::conflict(CHANGED_SINCE_PREVIEW));
            }
            Some(want)
        }
        None => None,
    };
    let pid = id.clone();
    let after = shared
        .db
        .rpc(move |s| async move { s.set_project_trusted(pid, trusted).await })
        .await?;
    if after.trusted {
        let digest = match approved {
            Some(d) => d,
            None => shared.projects.digest(&after.root).await,
        };
        for sid in shared.projects.watch().rebase(&after.id, digest) {
            if let Err(e) = shared.turn_digests.record(&shared.db, &sid, &digest).await {
                tracing::warn!(error = %e.message, "recording a turn's configuration digest failed");
            }
        }
        if let Err(e) = shared
            .turn_digests
            .rebase_settled(&shared.db, &after.id, &digest)
            .await
        {
            tracing::warn!(error = %e.message, "storing a project's configuration digest failed");
        }
    } else {
        shared.projects.forget(&after.id);
    }
    let project = one_with_local_config(after).await;
    if before.trusted != project.trusted {
        tracing::info!(
            project = %project.id,
            trusted = project.trusted,
            reason = %reason,
            "project trust changed"
        );
        shared
            .feed
            .publish(EventPayload::ProjectChanged(ProjectChangedData {
                project: project.clone(),
                removed: false,
                reason: Some(reason),
            }));
    }
    Ok(project)
}
