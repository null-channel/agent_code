//! Manual worktree pushes land on main without checking out or moving
//! the project's local main branch.

use std::path::{Path, PathBuf};

use crate::remote_error::RemoteError;
use crate::remote_git::{Reach, RemoteGit};

impl RemoteGit {
    fn git_dir(&self, dir: &Path) -> Result<PathBuf, RemoteError> {
        let path = self.git(
            dir,
            &["rev-parse", "--absolute-git-dir"],
            self.limits.push,
            Reach::Local,
        )?;
        Ok(PathBuf::from(path.trim_end()))
    }

    /// Never commit an unfinished merge or abort a rebase the user started.
    pub(super) fn check_rebase_state(&self, dir: &Path) -> Result<(), RemoteError> {
        let git = self.git_dir(dir)?;
        for marker in [
            "rebase-merge",
            "rebase-apply",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "sequencer",
        ] {
            if git.join(marker).exists() {
                return Err(RemoteError::State(
                    "finish the Git operation in the worktree before pushing to main".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Returns the exact tip to send. Keep the original commit on failure
    /// so the session event points to the work restored by rebase --abort.
    pub(super) fn rebase_onto_main(
        &self,
        dir: &Path,
        commit: &mut Option<String>,
    ) -> Result<String, RemoteError> {
        self.git(
            dir,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "origin",
                "refs/heads/main:refs/remotes/origin/main",
            ],
            self.limits.fetch,
            Reach::Network,
        )?;
        let limit = self.limits.push;
        let base = self.git(
            dir,
            &["rev-parse", "--verify", "refs/remotes/origin/main"],
            limit,
            Reach::Local,
        )?;
        let base = base.trim();
        if self
            .git_probe(dir, &["merge-base", "HEAD", base])?
            .is_none()
        {
            return Err(RemoteError::State(
                "the worktree and origin/main have no common ancestor".to_owned(),
            ));
        }
        // Leave other branches alone. The config override also works on
        // versions of Git that predate the --no-update-refs flag.
        let rebase = self
            .git_ran(
                dir,
                &[
                    "-c",
                    "rebase.updateRefs=false",
                    "rebase",
                    "--no-autostash",
                    "--rebase-merges",
                    base,
                ],
                limit,
                (Reach::Local, &[]),
                &[],
            )
            .and_then(|ran| ran.ok("git rebase"));
        if let Err(err) = rebase {
            let git = self.git_dir(dir)?;
            if !git.join("rebase-merge").exists() && !git.join("rebase-apply").exists() {
                return Err(err);
            }
            let message = match self.git(dir, &["rebase", "--abort"], limit, Reach::Local) {
                Ok(_) => "rebase onto origin/main was aborted. Your commits are still on the session branch".to_owned(),
                Err(abort) => format!(
                    "could not rebase onto origin/main or abort the rebase. Check the worktree before retrying ({abort})"
                ),
            };
            return Err(RemoteError::Conflict {
                message,
                detail: Some(err.sentence()),
            });
        }
        let head = self.git(dir, &["rev-parse", "--verify", "HEAD"], limit, Reach::Local)?;
        let head = head.trim().to_owned();
        if commit.is_some() && head != base {
            *commit = Some(head.clone());
        }
        Ok(head)
    }

    /// Identify work published on a branch that is still outside origin/main.
    /// Publishing a branch at an unchanged base is not evidence of new work.
    pub fn pending_main(&self, dir: &Path, branch: &str) -> Result<Option<String>, RemoteError> {
        let published = format!("refs/remotes/origin/{branch}");
        let tip = self.git_probe(dir, &["rev-parse", "--verify", &published])?;
        let pending = self.git_probe(
            dir,
            &["rev-list", "-1", "refs/remotes/origin/main..HEAD", "--"],
        )?;
        Ok(tip.filter(|head| Some(head) == pending.as_ref()))
    }

    /// Local evidence only. A missing main ref, a checkout that moved on,
    /// or a merge that rewrote the commit cannot confirm acceptance.
    pub fn merged_into_main(
        &self,
        dir: &Path,
        branch: &str,
        head: &str,
        origin: &str,
    ) -> Result<bool, RemoteError> {
        if self
            .git_probe(
                dir,
                &[
                    "merge-base",
                    "--is-ancestor",
                    "HEAD",
                    "refs/remotes/origin/main",
                ],
            )?
            .is_none()
        {
            return Ok(false);
        }
        self.check_rebase_state(dir)?;
        let status = self.status(dir)?;
        Ok(status.branch.as_deref() == Some(branch)
            && status.remote.is_some_and(|r| r.key == origin)
            && status.changed == 0
            && self
                .git_probe(dir, &["rev-parse", "--verify", "HEAD"])?
                .as_deref()
                == Some(head))
    }
}
