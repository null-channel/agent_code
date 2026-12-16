//! A working directory's branch against `origin`: fetch and fast-forward,
//! status, and push (docs/machines-and-git.md sections 4 and 5).

use std::path::{Path, PathBuf};

use ac_protocol::model::ProjectRemote;

use crate::remote_error::RemoteError;
use crate::remote_git::{Reach, RemoteGit};
use crate::remote_url::project_remote;

/// Where a working directory's branch stands against `origin`, from what
/// is on disk (nothing is fetched).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchStatus {
    /// The directory is in a git working tree.
    pub git: bool,
    /// The branch checked out; `None` for a detached `HEAD`.
    pub branch: Option<String>,
    /// `origin`, credentials removed.
    pub remote: Option<ProjectRemote>,
    /// Files with uncommitted changes, untracked files that are not
    /// ignored included.
    pub changed: u32,
    /// `refs/remotes/origin/<branch>` exists.
    pub published: bool,
    /// Commits on the branch the remote's copy lacks (when published).
    pub ahead: Option<u32>,
    /// Commits on the remote's copy the branch lacks (when published).
    pub behind: Option<u32>,
    /// Commits on the branch that no ref of `origin` holds.
    pub unpushed: u32,
}

impl BranchStatus {
    /// True when a push would commit something or send commits: changed
    /// files, commits the remote's copy lacks, or commits of an
    /// unpublished branch that `origin` does not have.
    pub fn has_work(&self) -> bool {
        self.changed > 0
            || self.ahead.is_some_and(|a| a > 0)
            || (!self.published && self.unpushed > 0)
    }
}

/// What [`RemoteGit::fetch_and_forward`] did after fetching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forward {
    /// The branch was strictly behind its upstream and was fast-forwarded.
    Forwarded,
    /// Nothing to bring in.
    UpToDate,
    /// The checkout has changes; left alone.
    Dirty,
    /// The branch has commits of its own; left alone.
    Diverged,
    /// No branch, or one that tracks nothing on `origin`; left alone.
    NoUpstream,
}

/// The outcome of a push attempt: what it did before it succeeded or
/// failed, so a failure can still name the commit it made.
#[derive(Debug)]
pub struct PushAttempt {
    /// The directory is in a git repository (else nothing was tried).
    pub git: bool,
    /// The destination branch, when one is checked out.
    pub branch: Option<String>,
    /// The commit made, as a full hash, when there was something to commit
    /// and the commit worked.
    pub commit: Option<String>,
    /// `Ok(true)` when commits went to the remote, `Ok(false)` when it
    /// already had everything.
    pub result: Result<bool, RemoteError>,
}

fn count(text: &str) -> u32 {
    text.trim().parse().unwrap_or(0)
}

impl RemoteGit {
    /// The top level of the working tree `dir` is in, or `None`.
    fn toplevel(&self, dir: &Path) -> Result<Option<PathBuf>, RemoteError> {
        Ok(self
            .git_probe(dir, &["rev-parse", "--show-toplevel"])?
            .filter(|t| !t.is_empty())
            .map(PathBuf::from))
    }

    /// `origin` of the repository `dir` is in, credentials removed.
    pub fn origin(&self, dir: &Path) -> Result<Option<ProjectRemote>, RemoteError> {
        let Some(top) = self.toplevel(dir)? else {
            return Ok(None);
        };
        let url = self.git_probe(dir, &["config", "--get", "remote.origin.url"])?;
        Ok(url.and_then(|u| project_remote(&u, Some(&top))))
    }

    /// [`BranchStatus`] of `dir`. Local only.
    pub fn status(&self, dir: &Path) -> Result<BranchStatus, RemoteError> {
        let Some(top) = self.toplevel(dir)? else {
            return Ok(BranchStatus::default());
        };
        let mut st = BranchStatus {
            git: true,
            ..BranchStatus::default()
        };
        st.remote = self
            .git_probe(dir, &["config", "--get", "remote.origin.url"])?
            .and_then(|u| project_remote(&u, Some(&top)));
        st.branch = self
            .git_probe(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])?
            .filter(|b| !b.is_empty());
        let porcelain = self.git(
            dir,
            &[
                "status",
                "--porcelain",
                "-z",
                "--untracked-files=all",
                "--no-renames",
                "--ignore-submodules=dirty",
            ],
            self.limits.push,
            Reach::Local,
        )?;
        st.changed = porcelain.split('\0').filter(|e| !e.is_empty()).count() as u32;
        let has_head = self
            .git_probe(dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?
            .is_some();
        if let Some(b) = &st.branch {
            let theirs = format!("refs/remotes/origin/{b}");
            st.published = self
                .git_probe(dir, &["rev-parse", "--verify", "--quiet", theirs.as_str()])?
                .is_some();
            if st.published && has_head {
                let range = format!("HEAD...{theirs}");
                let lr = self
                    .git_probe(
                        dir,
                        &["rev-list", "--left-right", "--count", range.as_str()],
                    )?
                    .unwrap_or_default();
                let mut it = lr.split_whitespace();
                st.ahead = Some(it.next().map_or(0, count));
                st.behind = Some(it.next().map_or(0, count));
            }
        }
        if has_head {
            st.unpushed = self
                .git_probe(
                    dir,
                    &["rev-list", "--count", "HEAD", "--not", "--remotes=origin"],
                )?
                .map_or(0, |c| count(&c));
        }
        Ok(st)
    }

    /// `git fetch origin`, then, when the checkout is clean, on a branch
    /// that tracks one of `origin`'s and strictly behind it, `git merge
    /// --ff-only`. Fails only when the fetch fails.
    pub fn fetch_and_forward(&self, root: &Path) -> Result<Forward, RemoteError> {
        self.git(
            root,
            &["fetch", "--quiet", "origin"],
            self.limits.fetch,
            Reach::Network,
        )?;
        let text = self.git(
            root,
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=normal",
                "--ignore-submodules=dirty",
            ],
            self.limits.push,
            Reach::Local,
        )?;
        let mut upstream = None;
        let (mut ahead, mut behind) = (0u32, 0u32);
        let mut dirty = false;
        for entry in text.split('\0').filter(|e| !e.is_empty()) {
            if let Some(u) = entry.strip_prefix("# branch.upstream ") {
                upstream = Some(u.to_owned());
            } else if let Some(ab) = entry.strip_prefix("# branch.ab ") {
                for part in ab.split_whitespace() {
                    if let Some(a) = part.strip_prefix('+') {
                        ahead = count(a);
                    } else if let Some(b) = part.strip_prefix('-') {
                        behind = count(b);
                    }
                }
            } else if !entry.starts_with('#') {
                dirty = true;
            }
        }
        let Some(upstream) = upstream.filter(|u| u.starts_with("origin/")) else {
            return Ok(Forward::NoUpstream);
        };
        if dirty {
            return Ok(Forward::Dirty);
        }
        match (ahead, behind) {
            (_, 0) => Ok(Forward::UpToDate),
            (0, _) => {
                self.git(
                    root,
                    &["merge", "--ff-only", "--quiet", upstream.as_str()],
                    self.limits.push,
                    Reach::Local,
                )?;
                Ok(Forward::Forwarded)
            }
            _ => Ok(Forward::Diverged),
        }
    }

    /// The repository's default branch: what `refs/remotes/origin/HEAD`
    /// names, else (with `ask`) what `origin` says its `HEAD` is.
    pub fn default_branch(&self, dir: &Path, ask: bool) -> Option<String> {
        if let Ok(Some(r)) = self.git_probe(
            dir,
            &[
                "symbolic-ref",
                "--quiet",
                "--short",
                "refs/remotes/origin/HEAD",
            ],
        ) && let Some(b) = r.strip_prefix("origin/")
        {
            return Some(b.to_owned());
        }
        if !ask {
            return None;
        }
        let out = self
            .git(
                dir,
                &["ls-remote", "--symref", "origin", "HEAD"],
                self.limits.fetch,
                Reach::Network,
            )
            .ok()?;
        out.lines().find_map(|l| {
            let rest = l.strip_prefix("ref: refs/heads/")?;
            let (branch, _) = rest.split_once('\t')?;
            Some(branch.to_owned())
        })
    }

    /// Commits everything uncommitted in `dir` (`git add -A`, then a commit
    /// with `message`) and pushes the branch to `origin` under its own name,
    /// setting it as the branch's upstream. Never forced. A push the remote
    /// refuses because it has commits the branch lacks is
    /// [`RemoteError::Conflict`].
    pub fn push(&self, dir: &Path, message: &str) -> PushAttempt {
        self.push_attempt(dir, message, None)
    }

    /// Rebase the session's worktree branch onto origin/main and push it
    /// directly to main without publishing or changing its upstream.
    pub fn push_to_main(&self, dir: &Path, message: &str, branch: &str) -> PushAttempt {
        self.push_attempt(dir, message, Some(branch))
    }

    fn push_attempt(&self, dir: &Path, message: &str, worktree: Option<&str>) -> PushAttempt {
        let mut attempt = PushAttempt {
            git: false,
            branch: None,
            commit: None,
            result: Ok(false),
        };
        attempt.result = self.push_inner(dir, message, worktree, &mut attempt);
        attempt
    }

    fn push_inner(
        &self,
        dir: &Path,
        message: &str,
        worktree: Option<&str>,
        attempt: &mut PushAttempt,
    ) -> Result<bool, RemoteError> {
        let commit_out = &mut attempt.commit;
        let st = self.status(dir)?;
        if !st.git {
            return Err(RemoteError::State(
                "the working directory is not in a git repository".to_owned(),
            ));
        }
        attempt.git = true;
        let Some(branch) = st.branch.clone() else {
            return Err(RemoteError::State(
                "no branch is checked out (a detached HEAD)".to_owned(),
            ));
        };
        attempt.branch = Some(if worktree.is_some() {
            "main".to_owned()
        } else {
            branch.clone()
        });
        if st.remote.is_none() {
            return Err(RemoteError::State(
                "the repository has no `origin` remote".to_owned(),
            ));
        }
        if let Some(expected) = worktree {
            if branch != expected {
                return Err(RemoteError::State(format!(
                    "switch back to the session branch `{expected}` before pushing to main"
                )));
            }
            self.check_rebase_state(dir)?;
        }
        if st.changed > 0 {
            let limit = self.limits.push;
            self.git(dir, &["add", "-A"], limit, Reach::Local)?;
            self.git(
                dir,
                &["commit", "--quiet", "-m", message],
                limit,
                Reach::Local,
            )?;
            *commit_out = self
                .git_probe(dir, &["rev-parse", "--verify", "HEAD"])?
                .filter(|c| !c.is_empty());
        }
        if worktree.is_some() {
            let head = self.rebase_onto_main(dir, commit_out)?;
            return self.push_ref(dir, &format!("{head}:refs/heads/main"), false);
        }
        if commit_out.is_none() && st.published && st.ahead == Some(0) {
            // The remote's copy already has the branch's commits.
            return Ok(false);
        }
        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        self.push_ref(dir, &refspec, true)
    }

    fn push_ref(&self, dir: &Path, refspec: &str, set_upstream: bool) -> Result<bool, RemoteError> {
        let mut args = vec!["push", "--porcelain"];
        if set_upstream {
            args.push("--set-upstream");
        }
        args.extend(["origin", refspec]);
        let ran = self.git_ran(dir, &args, self.limits.push, (Reach::Network, &[]), &[])?;
        let wanted = format!("\t{refspec}\t");
        let line = ran.stdout.lines().find(|l| l.contains(&wanted));
        let flag = line.and_then(|l| l.chars().next());
        // `[rejected]` is a push that is not a fast-forward; `[remote
        // rejected]` is the remote's own refusal (a hook, a protection).
        let behind = line.is_some_and(|l| l.contains("[rejected]"));
        match (ran.success, flag) {
            (true, Some('=')) => Ok(false),
            (true, _) => Ok(true),
            (false, Some('!')) if behind => Err(RemoteError::Conflict {
                message: "the remote has commits the branch lacks; bring them in first".to_owned(),
                detail: Some(ran.tail),
            }),
            (false, _) => Err(RemoteError::Failed {
                what: "git push".to_owned(),
                detail: ran.tail,
            }),
        }
    }
}
