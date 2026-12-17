//! Pushing a session's work (docs/machines-and-git.md section 5):
//! `workspace/push`, `workspace/pull_request`, the automatic push after a
//! turn (`auto_push`), and keeping `auto_push` the server's own setting.
//!
//! A push runs on the session's actor, so it never overlaps a turn of the
//! session: while a turn runs it is `conflict`, and a turn cannot start
//! while a push runs. Every push the actor runs in a git repository ends
//! in a durable `workspace.pushed` event, with `error` when it failed.

use std::path::Path;

use ac_protocol::ErrorObject;
use ac_protocol::events::{EventPayload, WorkspacePushedData};
use ac_protocol::methods::{
    SessionSetConfigResult, WorkspacePullRequestParams, WorkspacePullRequestResult,
    WorkspacePushResult,
};
use ac_protocol::model::{ConfigEffect, ConfigValue, SessionConfig, SessionPatch, Workspace};
use ac_workspace::remote_url::github_repo;
use ac_workspace::{PullRequestSpec, RemoteError};

use super::Actor;
use crate::config::ArchiveAfterPush;
use crate::services::remote::{GITHUB, PUSH, blocking, remote_git};

/// A pull request can still fail after its push succeeds. Never treat
/// that intermediate step as the user finishing the session.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PushSource {
    Manual,
    Finish,
    AfterTurn,
    PullRequest,
}

impl PushSource {
    fn eligible(self, rule: ArchiveAfterPush, data: &WorkspacePushedData) -> bool {
        if !data.pushed || data.error.is_some() || self == Self::PullRequest {
            return false;
        }
        if self == Self::Finish {
            return data.commit.is_some();
        }
        match rule {
            ArchiveAfterPush::CommitAndPush => self == Self::Manual && data.commit.is_some(),
            ArchiveAfterPush::Manual => self == Self::Manual,
            ArchiveAfterPush::All => true,
            ArchiveAfterPush::Never => false,
        }
    }
}

/// The commit message when neither the caller nor the session's title
/// gives one.
pub(crate) const DEFAULT_MESSAGE: &str = "agentcode session";

/// `config` as a driver is given it: without the server's own settings.
pub(crate) fn for_driver(mut config: SessionConfig) -> SessionConfig {
    config.auto_push = None;
    config
}

/// True for a branch that is taken as the default one when the remote's
/// default is not known locally.
fn usual_default(branch: &str) -> bool {
    matches!(branch, "main" | "master")
}

impl Actor {
    /// `config` as a driver reported it, with the server's own settings
    /// (`auto_push`) as the session has them.
    pub(super) fn keep_server_settings(&self, mut config: SessionConfig) -> SessionConfig {
        config.auto_push = self.session.config.auto_push;
        config
    }

    /// `session/set_config` of `auto_push`: the server's setting, never
    /// passed to the driver.
    pub(super) async fn set_auto_push(
        &mut self,
        value: ConfigValue,
    ) -> Result<SessionSetConfigResult, ErrorObject> {
        let ConfigValue::Bool(on) = value else {
            return Err(ErrorObject::invalid_param(
                "value",
                "`auto_push` takes true or false",
            ));
        };
        let mut config = self.session.config.clone();
        config.auto_push = Some(on);
        if config != self.session.config {
            let mut batch = self.batch();
            self.add_patch(
                &mut batch,
                SessionPatch {
                    config: Some(config),
                    ..SessionPatch::default()
                },
            );
            self.commit(batch).await?;
        }
        Ok(SessionSetConfigResult {
            effect: ConfigEffect::Immediate,
            config: self.session.config.clone(),
        })
    }

    /// The commit message: `given`, else the session's title, else
    /// [`DEFAULT_MESSAGE`].
    fn message(&self, given: Option<String>) -> String {
        given
            .filter(|m| !m.trim().is_empty())
            .or_else(|| self.session.title.clone().filter(|t| !t.trim().is_empty()))
            .unwrap_or_else(|| DEFAULT_MESSAGE.to_owned())
    }

    /// A reviewed session button always requires both Git steps, regardless
    /// of the archive policy for ordinary pushes.
    pub(super) async fn finish_workflow(
        &mut self,
        seq: u64,
        message: String,
    ) -> Result<WorkspacePushResult, ErrorObject> {
        if self.session.last_seq != seq
            || self.session.archived
            || !self.requests.is_empty()
            || !self.items.is_empty()
        {
            return Err(ErrorObject::conflict("session changed, archived or busy"));
        }
        let result = self.push_work(Some(message), PushSource::Finish).await?;
        if result.commit.is_none() || !result.pushed {
            return Err(ErrorObject::invalid_state(
                "no new commit was pushed, session left open",
            ));
        }
        Ok(result)
    }

    /// `workspace/push`, and the push of `workspace/pull_request` and of
    /// `auto_push`.
    pub(super) async fn push_work(
        &mut self,
        message: Option<String>,
        source: PushSource,
    ) -> Result<WorkspacePushResult, ErrorObject> {
        crate::questions::require_workspace(&self.project.id)?;
        if self.turn.is_some() {
            return Err(ErrorObject::conflict(
                "a turn is running; push when it has ended",
            ));
        }
        let rg = remote_git(&self.shared).ok_or_else(|| ErrorObject::unsupported(PUSH))?;
        let path = self.ctx().path;
        if !Path::new(&path).is_dir() {
            return Err(ErrorObject::invalid_state(
                "the session's working directory is missing",
            ));
        }
        let message = self.message(message);
        // Only a manual push should land a worktree on main. A pull
        // request needs its own branch, as does an unattended backup.
        let worktree = match (&self.session.workspace, source) {
            (Workspace::Worktree(w), PushSource::Manual | PushSource::Finish) => {
                Some(w.branch.clone())
            }
            _ => None,
        };
        let attempt = blocking(move || {
            let dir = Path::new(&path);
            if source == PushSource::Finish {
                let status = rg.status(dir).map_err(|e| e.to_error_object())?;
                if status.changed == 0 {
                    return Err(ErrorObject::invalid_state(
                        "nothing to commit, session left open",
                    ));
                }
            }
            Ok(match worktree {
                Some(branch) => rg.push_to_main(dir, &message, &branch),
                None => rg.push(dir, &message),
            })
        })
        .await??;
        if attempt.git {
            let mut batch = self.batch();
            let data = WorkspacePushedData {
                branch: attempt.branch.clone().unwrap_or_else(|| "HEAD".to_owned()),
                commit: attempt.commit.clone(),
                pushed: matches!(attempt.result, Ok(true)),
                automatic: source == PushSource::AfterTurn,
                error: attempt.result.as_ref().err().map(RemoteError::sentence),
            };
            let rule = self.shared.feed.hooks.archive_rule();
            let eligible = source.eligible(rule, &data)
                && !self.session.archived
                && self.requests.is_empty()
                && self.items.is_empty();
            // The destination is what matters. A published session branch
            // can still be waiting for review.
            let archive = eligible && data.branch == "main";
            batch.append_event_at(self.shared.now(), EventPayload::WorkspacePushed(data));
            // The archive and its event must survive a restart together with
            // the push. Never hide a session that is still waiting for input.
            if archive {
                self.add_patch(
                    &mut batch,
                    SessionPatch {
                        archived: Some(true),
                        ..SessionPatch::default()
                    },
                );
            }
            if eligible || source == PushSource::PullRequest {
                self.commit(batch).await?;
                if eligible
                    && !archive
                    && let Some(branch) = &attempt.branch
                {
                    let policy = (source != PushSource::Finish).then_some(rule);
                    crate::workflows::merge::track(&self.shared, &self.session, branch, policy)
                        .await;
                }
            } else {
                self.commit_logged(batch).await;
            }
        }
        let pushed = attempt.result.map_err(|e| e.to_error_object())?;
        Ok(WorkspacePushResult {
            branch: attempt.branch.unwrap_or_default(),
            commit: attempt.commit,
            pushed,
        })
    }

    /// `workspace/pull_request`: push, then the pull request open for the
    /// branch, or a new one.
    pub(super) async fn pull_request(
        &mut self,
        p: WorkspacePullRequestParams,
    ) -> Result<WorkspacePullRequestResult, ErrorObject> {
        crate::questions::require_workspace(&self.project.id)?;
        if self.turn.is_some() {
            return Err(ErrorObject::conflict(
                "a turn is running; push when it has ended",
            ));
        }
        let rg = remote_git(&self.shared).ok_or_else(|| ErrorObject::unsupported(PUSH))?;
        if rg.gh.is_none() {
            return Err(ErrorObject::unsupported(GITHUB));
        }
        let path = self.ctx().path;
        let (st, default) = {
            let (rg, path) = (rg.clone(), path.clone());
            blocking(move || {
                let st = rg.status(Path::new(&path));
                let default = rg.default_branch(Path::new(&path), true);
                (st, default)
            })
            .await?
        };
        let st = st.map_err(|e| e.to_error_object())?;
        let repo = st
            .remote
            .as_ref()
            .and_then(github_repo)
            .ok_or_else(|| ErrorObject::invalid_state("the remote is not on github.com"))?;
        let branch = st.branch.clone().ok_or_else(|| {
            ErrorObject::invalid_state("no branch is checked out (a detached HEAD)")
        })?;
        let is_default = match &default {
            Some(d) => *d == branch,
            None => usual_default(&branch),
        };
        if is_default {
            return Err(ErrorObject::invalid_state(
                "the branch is the repository's default branch; a pull request needs a branch \
                 of its own (start the session in a worktree)",
            ));
        }
        let title = self.message(p.title);
        self.push_work(Some(title.clone()), PushSource::PullRequest)
            .await?;
        let body = p.body.unwrap_or_default();
        let draft = p.draft;
        let head = branch.clone();
        let result = blocking(move || {
            let dir = Path::new(&path);
            if let Some(url) = rg.open_pull_request(dir, &repo, &branch)? {
                return Ok(WorkspacePullRequestResult {
                    url,
                    created: false,
                });
            }
            let url = rg.create_pull_request(
                dir,
                &PullRequestSpec {
                    repo: &repo,
                    branch: &branch,
                    title: &title,
                    body: &body,
                    draft,
                },
            )?;
            Ok(WorkspacePullRequestResult { url, created: true })
        })
        .await?
        .map_err(|e: RemoteError| e.to_error_object())?;
        // Only a successfully opened or found PR qualifies. Its branch
        // might already have been pushed before this request.
        let rule = self.shared.feed.hooks.archive_rule();
        if rule != ArchiveAfterPush::Never && head != "main" && !self.session.archived {
            crate::workflows::merge::track(&self.shared, &self.session, &head, Some(rule)).await;
        }
        Ok(result)
    }

    /// After a turn completed, with `auto_push` on: what `workspace/push`
    /// does, when there is something to commit or push. Its outcome is
    /// only in the `workspace.pushed` event.
    pub(super) async fn auto_push(&mut self) {
        if self.session.config.auto_push != Some(true) || self.turn.is_some() {
            return;
        }
        let Some(rg) = remote_git(&self.shared) else {
            return;
        };
        let path = self.ctx().path;
        let work = blocking(move || rg.status(Path::new(&path))).await;
        match work {
            Ok(Ok(st)) if st.git && st.has_work() => {}
            Ok(Err(e)) => {
                tracing::warn!(session = %self.sid, error = %e.sentence(), "reading the status for an automatic push failed");
                return;
            }
            _ => return,
        }
        if let Err(e) = self.push_work(None, PushSource::AfterTurn).await {
            tracing::info!(session = %self.sid, error = %e.message, "the automatic push failed");
        }
    }
}
