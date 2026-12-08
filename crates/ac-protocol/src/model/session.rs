//! Sessions and turns.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::driver::RateLimitInfo;
use crate::ids::{AgentId, ProjectId, SessionId, TurnId};
use crate::model::capabilities::{Capabilities, ConfigValue, PermissionMode};
use crate::model::usage::Usage;
use crate::timestamp::Timestamp;
use crate::{open_enum, open_union};

/// One conversation with one agent in one project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Session {
    /// The session's id.
    pub id: SessionId,
    /// The project it works in.
    pub project_id: ProjectId,
    /// The agent it runs.
    pub agent_id: AgentId,
    /// A short title. Absent until set by a person or generated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What the session is doing.
    pub status: SessionStatus,
    /// Archived sessions are hidden from default lists.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub archived: bool,
    /// Where the agent works.
    pub workspace: Workspace,
    /// The current model, effort, permission mode and driver options.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub config: SessionConfig,
    /// The driver's capabilities for this session. Authoritative for what
    /// the session supports and, in `capabilities.config`, for what can be
    /// set now; may change during the session (`session.updated`).
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub capabilities: Capabilities,
    /// Totals over all turns, rewound turns included (their tokens were
    /// spent). See `Usage` for how members are totalled.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub usage: Usage,
    /// The `seq` of the latest durable event. 0 before any.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub last_seq: u64,
    /// What went wrong, when `status` is `error`. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The latest known rate-limit state, so a client that joins late sees
    /// it. Clients replace it with the `info` of each `rate_limit.updated`
    /// event. Absent when the agent has reported none (or lacks the
    /// `rate_limits` capability).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit: Option<RateLimitInfo>,
    /// Where the session was forked from, for a session created by
    /// `session/fork`. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<ForkOrigin>,
    /// When it was created.
    pub created_at: Timestamp,
    /// When any of its fields last changed.
    pub updated_at: Timestamp,
}

/// Where a forked session came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ForkOrigin {
    /// The original session. It may since have been deleted.
    pub session_id: SessionId,
    /// The last turn of the original that the fork contains.
    pub turn_id: TurnId,
}

/// The lighter form of a session for lists and the server feed: no config,
/// capabilities or usage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSummary {
    /// The session's id.
    pub id: SessionId,
    /// The project it works in.
    pub project_id: ProjectId,
    /// The agent it runs.
    pub agent_id: AgentId,
    /// A short title. Absent until set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What the session is doing.
    pub status: SessionStatus,
    /// Archived sessions are hidden from default lists.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub archived: bool,
    /// Where the agent works.
    pub workspace: Workspace,
    /// When it was created.
    pub created_at: Timestamp,
    /// When any of its fields last changed.
    pub updated_at: Timestamp,
}

impl From<&Session> for SessionSummary {
    fn from(s: &Session) -> Self {
        Self {
            id: s.id.clone(),
            project_id: s.project_id.clone(),
            agent_id: s.agent_id.clone(),
            title: s.title.clone(),
            status: s.status.clone(),
            archived: s.archived,
            workspace: s.workspace.clone(),
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

open_enum! {
    /// What a session is doing.
    pub enum SessionStatus {
        /// No turn running.
        Idle = "idle",
        /// A turn is running.
        Running = "running",
        /// At least one request is open, whether or not a turn is running.
        Waiting = "waiting",
        /// The driver failed; see `error`. A new turn may recover it.
        Error = "error",
        /// The driver session is closed; it reopens on the next turn if the
        /// driver supports `resume`.
        Closed = "closed",
    }
}

open_union! {
    /// Where a session's agent works, tagged by `mode`. Every mode has a
    /// `path`: the absolute directory the agent works in.
    #[tag = "mode"]
    pub enum Workspace {
        /// Directly in the project root.
        InPlace = "in_place" (InPlaceWorkspace),
        /// In a git worktree created for the session.
        Worktree = "worktree" (WorktreeWorkspace),
    }
}

/// Fields of an `in_place` workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InPlaceWorkspace {
    /// Absolute path of the project root.
    pub path: String,
}

/// Fields of a `worktree` workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeWorkspace {
    /// Absolute path of the worktree.
    pub path: String,
    /// The branch checked out in the worktree.
    pub branch: String,
    /// The ref the branch was created from, for example `main`.
    pub base_ref: String,
}

impl Workspace {
    /// The absolute path the agent works in. For a mode this version does
    /// not know, its `path` field if it has one.
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::InPlace(w) => Some(&w.path),
            Self::Worktree(w) => Some(&w.path),
            Self::Unknown(u) => u.fields.get("path").and_then(serde_json::Value::as_str),
        }
    }

    /// The mode.
    pub fn mode(&self) -> WorkspaceMode {
        WorkspaceMode::parse(self.tag())
    }
}

open_enum! {
    /// How a session's workspace is set up.
    #[default = InPlace]
    pub enum WorkspaceMode {
        /// Work in the project root. The default.
        InPlace = "in_place",
        /// Work in a new git worktree. Needs the server capability
        /// `workspace.worktrees` and a git project.
        Worktree = "worktree",
    }
}

/// The workspace requested in `session/create`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceSpec {
    /// In place or in a worktree.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub mode: WorkspaceMode,
    /// For `worktree`: the branch to create. Absent to let the server name
    /// it. Ignored for `in_place`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// For `worktree`: the ref to branch from. Absent for the project's
    /// current `HEAD`. Ignored for `in_place`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
}

/// A session's configuration. Each member is absent when the driver's
/// default applies.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionConfig {
    /// The model id, from the agent's `models`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The reasoning effort, from the model's `efforts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The permission mode, from the capabilities' `permission_modes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<PermissionMode>,
    /// Driver-defined options by `ConfigOption.key`. Empty when none are set.
    #[serde(
        default,
        deserialize_with = "crate::util::null_default",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub options: BTreeMap<String, ConfigValue>,
    /// Push the session's work after every turn: when a turn ends and left
    /// uncommitted changes or unpushed commits, the server does what
    /// `workspace/push` does and reports it with a `workspace.pushed`
    /// event. The server's setting, not the agent's: it is never passed to
    /// a driver. Absent means off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_push: Option<bool>,
}

impl SessionConfig {
    /// Sets one key as `session/set_config` does: `model`, `effort`,
    /// `permission_mode` and `auto_push` go to their members, anything else
    /// to `options`. Returns `false`, changing nothing, when a shared key
    /// gets a value of the wrong type (not a string; for `auto_push`, not a
    /// boolean).
    pub fn set(&mut self, key: &str, value: ConfigValue) -> bool {
        match key {
            "model" | "effort" | "permission_mode" => {
                let Some(s) = value.as_str() else {
                    return false;
                };
                match key {
                    "model" => self.model = Some(s.to_owned()),
                    "effort" => self.effort = Some(s.to_owned()),
                    _ => self.permission_mode = Some(PermissionMode::parse(s)),
                }
            }
            "auto_push" => {
                let ConfigValue::Bool(on) = value else {
                    return false;
                };
                self.auto_push = Some(on);
            }
            _ => {
                self.options.insert(key.to_owned(), value);
            }
        }
        true
    }
}

/// Changed fields of a session (`session.updated`). Each present member
/// replaces the session's value; absent members are unchanged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionPatch {
    /// New title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// New status. When it leaves `error`, clients drop `error`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<SessionStatus>,
    /// New archived flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    /// New workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Workspace>,
    /// New configuration, complete.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub config: Option<SessionConfig>,
    /// New capabilities, complete: for example after the driver reopened, or
    /// when the harness's options changed during the session (driver
    /// `config_changed` with `capabilities`).
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub capabilities: Option<Capabilities>,
    /// New session totals, complete.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub usage: Option<Usage>,
    /// The error, when `status` becomes `error`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// New `updated_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Timestamp>,
}

impl Session {
    /// Applies a `session.updated` patch.
    pub fn apply_patch(&mut self, p: &SessionPatch) {
        if let Some(v) = &p.title {
            self.title = Some(v.clone());
        }
        if let Some(v) = &p.status {
            if *v != SessionStatus::Error {
                self.error = None;
            }
            self.status = v.clone();
        }
        if let Some(v) = p.archived {
            self.archived = v;
        }
        if let Some(v) = &p.workspace {
            self.workspace = v.clone();
        }
        if let Some(v) = &p.config {
            self.config = v.clone();
        }
        if let Some(v) = &p.capabilities {
            self.capabilities = v.clone();
        }
        if let Some(v) = &p.usage {
            self.usage = v.clone();
        }
        if let Some(v) = &p.error {
            self.error = Some(v.clone());
        }
        if let Some(v) = p.updated_at {
            self.updated_at = v;
        }
    }
}

/// One user prompt and everything the agent does until it stops.
///
/// A turn starts only when a client calls `turn/start`; drivers never start
/// turns by themselves.
///
/// Rewinds: when `workspace/revert` rewinds the conversation, the undone
/// turns are kept, not deleted. Each gets `rewound_at`, stays in snapshots
/// and `session/items`, and keeps counting in usage (the tokens were spent).
/// The `turns.rewound` event announces it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Turn {
    /// The turn's id.
    pub id: TurnId,
    /// The session it belongs to.
    pub session_id: SessionId,
    /// Position in the session, starting at 0. Never reused: the turn after
    /// a rewind takes the next unused index, so indexes have gaps in the
    /// agent's conversation but not in the session's history.
    pub index: u32,
    /// Lifecycle state.
    pub status: TurnStatus,
    /// Why the agent stopped. Absent while `running`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<StopReason>,
    /// The model the turn ran on, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// When it started.
    pub started_at: Timestamp,
    /// When it ended. Absent while `running`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<Timestamp>,
    /// Usage for this turn; final once the turn completes.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub usage: Usage,
    /// Checkpoints taken around the turn. Absent when the project is not a
    /// git repository.
    #[serde(
        default,
        deserialize_with = "crate::util::opt_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub checkpoint: Option<TurnCheckpoint>,
    /// What went wrong, when `status` is `failed`. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When a `workspace/revert` removed this turn from the agent's
    /// conversation. Absent for a turn that is still part of it. A rewound
    /// turn stays in history and its usage stays counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewound_at: Option<Timestamp>,
}

impl Turn {
    /// True when a revert removed this turn from the agent's conversation.
    pub fn is_rewound(&self) -> bool {
        self.rewound_at.is_some()
    }
}

open_enum! {
    /// Lifecycle state of a turn. A reader that meets an unknown value treats
    /// the turn as ended (not `running`).
    pub enum TurnStatus {
        /// The agent is working.
        Running = "running",
        /// The agent stopped by itself.
        Completed = "completed",
        /// Stopped by `turn/interrupt`.
        Interrupted = "interrupted",
        /// Ended by an error.
        Failed = "failed",
    }
}

open_enum! {
    /// Why the agent stopped.
    pub enum StopReason {
        /// It finished.
        EndTurn = "end_turn",
        /// A person interrupted it.
        Interrupted = "interrupted",
        /// An error ended it.
        Error = "error",
        /// It hit the maximum number of model calls for a turn.
        MaxTurns = "max_turns",
        /// The model refused.
        Refusal = "refusal",
        /// Anything else.
        Other = "other",
    }
}

/// The checkpoints taken before and after a turn. Each is an opaque
/// checkpoint id (a git commit id) usable with `workspace/diff` via the turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnCheckpoint {
    /// Taken when the turn started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// Taken when the turn ended. Absent while running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

open_enum! {
    /// Which side of a turn a checkpoint is on.
    pub enum CheckpointPosition {
        /// Before the turn ran.
        Before = "before",
        /// After the turn ended.
        After = "after",
    }
}
