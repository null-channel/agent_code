//! `workspace/status`, `workspace/push` and `workspace/pull_request`: a
//! session's work against its project's remote.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::workspace::FileChange;
use crate::ids::SessionId;
use crate::model::ProjectRemote;
use crate::timestamp::Timestamp;

/// Params of `workspace/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceStatusParams {
    /// The session whose working directory is asked about.
    pub session_id: SessionId,
    /// Also say what a push would do, for a person to look over before it
    /// runs: the result's `files`, `commits` and `unpushed`.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub detail: bool,
}

/// Result of `workspace/status`: where a session's work stands against its
/// project's remote. Read from the working directory and the local copy of
/// the remote's branches; nothing is fetched.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceStatusResult {
    /// True when the working directory is in a git repository. When false
    /// every other member is absent or zero.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub git: bool,
    /// The branch checked out there. Absent when no branch is (a detached
    /// `HEAD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The repository's `origin` remote. Absent when it has none; then
    /// nothing can be pushed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<ProjectRemote>,
    /// Files with changes that are not committed, untracked files that are
    /// not ignored included.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub changed: u32,
    /// True when the remote has the branch, as far as the local copy of
    /// the remote's branches knows.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub published: bool,
    /// Commits on the branch that the remote's copy of it lacks. Absent
    /// when the branch is not `published`: then all of it is unpushed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead: Option<u32>,
    /// Commits on the remote's copy of the branch that the branch lacks.
    /// Absent when the branch is not `published`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<u32>,
    /// True when `workspace/pull_request` can work here: the remote is on
    /// `github.com`, the server found `gh`, and the branch is not the
    /// repository's default branch.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub pull_requests: bool,
    /// With `detail`: the files a push would commit, sorted by path. At
    /// most 200; `changed` counts them all.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub files: Vec<WorkspaceFile>,
    /// With `detail`: the commits a push would send, newest first: those
    /// the remote's copy of the branch lacks or, for a branch that is not
    /// `published`, those no branch of the remote has. At most 50;
    /// `unpushed` counts them all. The commit a push makes from `files`
    /// is not among them: it does not exist yet.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub commits: Vec<WorkspaceCommit>,
    /// With `detail`: how many commits a push would send, the one it makes
    /// from `files` not counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpushed: Option<u32>,
}

/// A file with changes that are not committed (`workspace/status` with
/// `detail`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceFile {
    /// Path relative to the top of the repository.
    pub path: String,
    /// What happened to the file since the last commit. A file git does
    /// not track yet is `added`.
    pub change: FileChange,
}

/// A commit that is not on the remote yet (`workspace/status` with
/// `detail`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceCommit {
    /// The commit, as a full hash.
    pub id: String,
    /// The first line of its message.
    pub subject: String,
    /// The name of who wrote it.
    pub author: String,
    /// When it was written.
    pub at: Timestamp,
}

/// Params of `workspace/push`: commit what the session's working directory
/// holds and push its branch to `origin`.
///
/// 1. When files have uncommitted changes, all of them are committed
///    (`git add -A`, then a commit) with `message`.
/// 2. The branch that is checked out is pushed to `origin` under its own
///    name, and follows it from then on. Nothing is forced.
///
/// For a session in a worktree that is the session's own branch. For a
/// session working in place it is whatever branch the project's directory
/// has checked out, and the commit takes every uncommitted change in that
/// directory, whoever made it.
///
/// `invalid_state` when the working directory is not in a git repository,
/// has no `origin`, or has no branch checked out, and when `git` fails (its
/// last lines are in `data.detail`); `conflict` while a turn is running and
/// when the remote refuses the push because it has commits the branch
/// lacks. With nothing to commit and nothing to push the call succeeds and
/// says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspacePushParams {
    /// The session whose work is pushed.
    pub session_id: SessionId,
    /// The commit message, when there is something to commit. Absent for
    /// the session's title, or `agentcode session` when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `workspace/push`. A `workspace.pushed` event follows in the
/// session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspacePushResult {
    /// The branch that was pushed.
    pub branch: String,
    /// The commit the call made, as a full hash. Absent when there was
    /// nothing to commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// True when commits went to the remote; false when it already had
    /// everything.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub pushed: bool,
}

/// Params of `workspace/pull_request`: push the session's work as
/// `workspace/push` does, then open a pull request for its branch on
/// GitHub with the `gh` program, or find the one that is already open.
///
/// `unsupported` when the server did not find `gh`; `invalid_state` when
/// the remote is not on `github.com`, when the branch is the repository's
/// default branch (a pull request needs a branch of its own: start the
/// session in a worktree), and when `gh` fails (its last lines are in
/// `data.detail`). The errors of `workspace/push` apply too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspacePullRequestParams {
    /// The session whose branch the pull request is for.
    pub session_id: SessionId,
    /// The pull request's title, and the commit message when there is
    /// something to commit. Absent for the session's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The pull request's description. Absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Open it as a draft.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub draft: bool,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `workspace/pull_request`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspacePullRequestResult {
    /// The pull request's address on GitHub.
    pub url: String,
    /// True when the call opened it; false when one was already open for
    /// the branch.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub created: bool,
}
