//! `workspace/*` and `fs/*`.

use std::borrow::Cow;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::{ProjectId, SessionId, TurnId};
use crate::model::{LineRange, ProjectRemote};
use crate::open_enum;

/// A point in a session's history for `workspace/diff` and `fs/read`:
/// `"start"`, `"now"` or a turn id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DiffPoint {
    /// The checkpoint before the session's first turn.
    Start,
    /// The working tree as it is now.
    Now,
    /// A turn: as `from`, the checkpoint before it; as `to` and as
    /// `fs/read`'s `at`, the checkpoint after it.
    Turn(TurnId),
}

impl fmt::Display for DiffPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start => f.write_str("start"),
            Self::Now => f.write_str("now"),
            Self::Turn(t) => f.write_str(t.as_str()),
        }
    }
}

impl Serialize for DiffPoint {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for DiffPoint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        match s.as_str() {
            "start" => Ok(Self::Start),
            "now" => Ok(Self::Now),
            other => TurnId::parse(other)
                .map(Self::Turn)
                .map_err(serde::de::Error::custom),
        }
    }
}

impl JsonSchema for DiffPoint {
    fn schema_name() -> Cow<'static, str> {
        "DiffPoint".into()
    }
    fn json_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A point in a session's history: `start` (before the first turn), `now` (the working tree), or a turn id (as `from`: before that turn; as `to` and as `fs/read`'s `at`: after it).",
            "anyOf": [
                { "type": "string", "enum": ["start", "now"] },
                g.subschema_for::<TurnId>(),
            ],
        })
    }
}

/// Params of `workspace/diff`. On a project without checkpoints (not a git
/// repository) this fails with `unsupported` and `data.capability`
/// `workspace.checkpoints`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceDiffParams {
    /// The session.
    pub session_id: SessionId,
    /// The older side. Absent for `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<DiffPoint>,
    /// The newer side. Absent for `now`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<DiffPoint>,
    /// Only these paths (relative to the workspace root). Absent for all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
}

/// Result of `workspace/diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceDiffResult {
    /// One entry per changed file, by path.
    pub files: Vec<FileDiff>,
}

/// The change to one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileDiff {
    /// Path relative to the workspace root (the new path for a rename).
    pub path: String,
    /// The old path for a rename. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    /// What happened to the file.
    pub change: FileChange,
    /// A unified diff. Empty for binary files.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub unified: String,
    /// Lines added.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub added: u32,
    /// Lines removed.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub removed: u32,
    /// True for binary files.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub binary: bool,
}

open_enum! {
    /// What happened to a file.
    pub enum FileChange {
        /// Created.
        Added = "added",
        /// Changed.
        Modified = "modified",
        /// Deleted.
        Deleted = "deleted",
        /// Moved, possibly with changes.
        Renamed = "renamed",
    }
}

/// Params of `workspace/revert`. What happens depends on the driver's
/// `rewind` capability (agents.md section 10). On a project without
/// checkpoints this fails with `unsupported` and `data.capability`
/// `workspace.checkpoints`.
///
/// When the conversation is rewound, the undone turns are kept with
/// `rewound_at` set and a durable `turns.rewound` event follows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceRevertParams {
    /// The session. Fails with `conflict` while a turn is running.
    pub session_id: SessionId,
    /// Revert to the checkpoint taken before this turn: the turn and every
    /// later one are undone.
    pub to_turn: TurnId,
    /// Only these files (relative to the workspace root). Absent for all.
    /// Setting it implies `files_only`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
    /// Restore files without rewinding the conversation; the agent gets a
    /// `files_reverted` notice at the start of the next turn. Required when
    /// the driver's `rewind` is `none`.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "crate::util::is_false"
    )]
    pub files_only: bool,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `workspace/revert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceRevertResult {
    /// Files restored, relative to the workspace root.
    pub files: Vec<String>,
    /// True when the conversation was rewound too.
    pub conversation_rewound: bool,
    /// The turns removed from the agent's conversation, oldest first: `to_turn`
    /// and every later turn not already rewound. Empty when the conversation
    /// was not rewound (as with `files_only`).
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub rewound_turn_ids: Vec<TurnId>,
}

/// Which root an `fs/*` call is scoped to: exactly one of `session_id` (the
/// session's workspace) and `project_id` (the project root) must be set. The
/// server rejects neither or both as `invalid_params`.
///
/// Paths in `fs/*` params are relative to the root. A path that escapes the
/// root (through `..` or a symbolic link) is `invalid_params` with
/// `data.field` naming the param (`path`), not `forbidden`, which only means a
/// missing scope.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsRoot {
    /// Scope to this session's workspace (worktree or project root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// Scope to this project's root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
}

/// Params of `fs/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsListParams {
    /// The root.
    #[serde(flatten)]
    pub root: FsRoot,
    /// Directory relative to the root. Empty or absent for the root itself.
    /// A path escaping the root is `invalid_params` (`data.field` `path`).
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub path: String,
}

/// Result of `fs/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsListResult {
    /// The directory's entries, directories first, then by name. Entries
    /// ignored by `.gitignore` are left out.
    pub entries: Vec<FsEntry>,
}

/// One directory entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsEntry {
    /// The entry's name.
    pub name: String,
    /// Path relative to the root.
    pub path: String,
    /// What it is.
    pub kind: FsEntryKind,
    /// Size in bytes, for files. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

open_enum! {
    /// What a directory entry is.
    pub enum FsEntryKind {
        /// A regular file.
        File = "file",
        /// A directory.
        Dir = "dir",
        /// A symbolic link.
        Symlink = "symlink",
        /// Anything else.
        Other = "other",
    }
}

/// Params of `fs/read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsReadParams {
    /// The root.
    #[serde(flatten)]
    pub root: FsRoot,
    /// File relative to the root. A path escaping the root is
    /// `invalid_params` (`data.field` `path`).
    pub path: String,
    /// Only these lines. Absent for the whole file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<LineRange>,
    /// Read the file as it was at this point: `start`, a turn id (the
    /// checkpoint after that turn, as `to` in `workspace/diff`) or `now`.
    /// Absent for the working tree (`now`). Needs a session root
    /// (`session_id`) and checkpoints; otherwise `unsupported` with
    /// `data.capability` `workspace.checkpoints`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<DiffPoint>,
}

/// Result of `fs/read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsReadResult {
    /// Path relative to the root.
    pub path: String,
    /// The content, in `encoding`.
    pub content: String,
    /// How `content` is encoded.
    pub encoding: FsEncoding,
    /// The file's full size in bytes.
    pub size: u64,
    /// True when the content was cut at the server's size limit.
    pub truncated: bool,
}

open_enum! {
    /// How file content is encoded in a response.
    pub enum FsEncoding {
        /// UTF-8 text.
        Utf8 = "utf8",
        /// Base64 of the raw bytes (binary or non-UTF-8 files).
        Base64 = "base64",
    }
}

/// Params of `fs/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsSearchParams {
    /// The root.
    #[serde(flatten)]
    pub root: FsRoot,
    /// What to look for: a fuzzy file name for `files`, a literal string for
    /// `content`.
    pub query: String,
    /// Search file names or contents.
    pub kind: FsSearchKind,
    /// Maximum matches. Absent for the server's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

open_enum! {
    /// What `fs/search` searches.
    pub enum FsSearchKind {
        /// File names.
        Files = "files",
        /// File contents.
        Content = "content",
    }
}

/// Result of `fs/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsSearchResult {
    /// Matches, best first for `files`, in file order for `content`.
    pub matches: Vec<FsMatch>,
    /// True when there were more than `limit`.
    pub truncated: bool,
}

/// One search match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FsMatch {
    /// Path relative to the root.
    pub path: String,
    /// 1-based line, for `content`. Absent for `files`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// The matching line, for `content`. Absent for `files`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Params of `workspace/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceStatusParams {
    /// The session whose working directory is asked about.
    pub session_id: SessionId,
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
