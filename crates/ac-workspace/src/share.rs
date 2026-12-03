//! Sharing checkpoints between sessions, for forks.
//!
//! A checkpoint commit lives as long as some hidden ref holds it. A fork's
//! copied turns name the parent's checkpoint commits, so the fork gets refs
//! of its own for them, under its own session directory
//! ([`crate::repo::shared_ref`]). Each session's refs then keep the commits
//! alive for exactly as long as that session exists: deleting one session's
//! refs never removes a commit another session still holds, because git only
//! collects commits that no ref reaches.

use std::collections::{BTreeMap, BTreeSet};

use ac_protocol::SessionId;

use crate::checkpoint::{Checkpoint, Repo};
use crate::error::{Result, WorkspaceError};
use crate::repo;

impl Repo<'_> {
    /// Every checkpoint commit `session` holds, mapped to one ref holding it.
    fn held_commits(&self, session: &SessionId) -> Result<BTreeMap<String, String>> {
        let dir = repo::session_ref_dir(session)?;
        let out = self
            .top_cmd()
            .args(["for-each-ref", "--format=%(objectname) %(refname)", &dir])
            .text()?;
        Ok(out
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(id, r)| (id.to_owned(), r.to_owned()))
            .collect())
    }

    /// The commit among `held` that `id` names: a hexadecimal commit id or
    /// a prefix of exactly one of them. Matched here rather than by git,
    /// which would read a short run of hex digits as a ref name first when
    /// a branch or tag of that name exists.
    fn full_commit(id: &str, held: &BTreeMap<String, String>) -> Option<String> {
        let hex = !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit());
        if !hex {
            return None;
        }
        let id = id.to_ascii_lowercase();
        let mut found = held.keys().filter(|c| c.starts_with(&id));
        let first = found.next()?;
        found.next().is_none().then(|| first.clone())
    }

    /// Makes the checkpoints `ids` of session `from` belong to session `to`
    /// as well: `to` gets its own ref for each commit. When `from`'s `start`
    /// is among them and `to` has no `start` yet, it becomes `to`'s `start`
    /// too. Every id must name a checkpoint `from` holds (any of its refs:
    /// turn checkpoints, `start`, safety snapshots, or checkpoints shared
    /// with it); otherwise nothing is written and the error is
    /// [`WorkspaceError::CheckpointNotFound`]. Sharing again is harmless.
    pub(crate) fn share_checkpoints(
        &self,
        from: &SessionId,
        to: &SessionId,
        ids: &[String],
    ) -> Result<Vec<Checkpoint>> {
        // Validate both names before reading anything.
        repo::session_ref_dir(to)?;
        let held = self.held_commits(from)?;
        let mut commits = BTreeSet::new();
        for id in ids {
            let full = Self::full_commit(id, &held)
                .ok_or_else(|| WorkspaceError::CheckpointNotFound { point: id.clone() })?;
            commits.insert(full);
        }
        let mut script = String::new();
        let mut shared = Vec::with_capacity(commits.len());
        for commit in &commits {
            let git_ref = repo::shared_ref(to, commit)?;
            script.push_str(&format!("update {git_ref} {commit}\n"));
            shared.push(Checkpoint {
                id: commit.clone(),
                git_ref,
            });
        }
        let to_start = repo::start_ref(to)?;
        if let Some(start) = self.ref_commit(&repo::start_ref(from)?)?
            && commits.contains(&start)
            && self.ref_commit(&to_start)?.is_none()
        {
            script.push_str(&format!("create {to_start} {start}\n"));
        }
        if !script.is_empty() {
            self.update_refs(script)?;
        }
        Ok(shared)
    }
}
