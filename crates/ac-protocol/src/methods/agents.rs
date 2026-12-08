//! `agent/*` and the `project/*` methods that list, add, remove, update and
//! reorder projects and browse for a new one's directory (trust and
//! configuration are in [`super::project`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, MachineId, ProjectId};
use crate::model::{AgentInfo, Project};
use crate::open_enum;

/// Params of `agent/list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentListParams {
    /// Also list the agents this project's own files (`.agentcode/`) define,
    /// when the project is trusted. Those carry `origin: project` and take
    /// the place of an agent with the same id in this result only; the
    /// server-wide list is unchanged. An untrusted project adds nothing.
    /// An unknown project is `not_found`. Absent: the built-in and
    /// user-configured agents only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Ask this machine's server instead of this one (`machine/list`). An
    /// unknown machine is `not_found`; one that is not connected is
    /// `unavailable`. Absent: this server's own machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<MachineId>,
}

/// Result of `agent/list`. Not paged: the list is short.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentListResult {
    /// Every configured agent, built-in ones first, then by id.
    pub agents: Vec<AgentInfo>,
}

/// Params of `agent/probe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentProbeParams {
    /// The agent to re-check.
    pub agent_id: AgentId,
    /// Look the agent up as `agent/list` with this `project_id` would: an
    /// agent defined by this trusted project's own files is found, and takes
    /// the place of an agent with the same id. An unknown project is
    /// `not_found`. Absent: the built-in and user-configured agents only.
    ///
    /// Probing an agent whose `origin` is `project` starts a program the
    /// project's files name, so it needs the `operate` scope as well as
    /// `read`; a connection without it gets `forbidden`. Probing any other
    /// agent needs `read` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Ask this machine's server instead of this one (`machine/list`). An
    /// unknown machine is `not_found`; one that is not connected is
    /// `unavailable`. Absent: this server's own machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<MachineId>,
}

/// Result of `agent/probe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentProbeResult {
    /// The agent with its fresh probe result. An `agent.changed` event
    /// follows on the server feed if anything changed.
    pub agent: AgentInfo,
}

/// Params of `project/list`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectListParams {}

/// Result of `project/list`. Not paged: the list is short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectListResult {
    /// Every project, archived ones included (clients filter on
    /// `archived`): by `position`, lowest first, then those without a
    /// position, by name.
    pub projects: Vec<Project>,
}

/// Params of `project/add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectAddParams {
    /// Path of an existing directory on the server's machine: absolute, or
    /// beginning with `~/` for the home directory of the server's user.
    /// Adding a root that is already a project returns that project; when
    /// that project is archived, adding it unarchives it (a
    /// `project.changed` event with reason `updated` follows).
    pub root: String,
    /// Display name. Absent for the root's last path component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Add the directory on this machine (`machine/list`): `root` is then a
    /// path there. An unknown machine is `not_found`; one that is not
    /// connected is `unavailable`. Absent: this server's own machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<MachineId>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `project/add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectAddResult {
    /// The project.
    pub project: Project,
}

/// Params of `project/remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectRemoveParams {
    /// The project to forget. Fails with `conflict` while it still has
    /// sessions; delete them first. Files are never touched.
    pub project_id: ProjectId,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `project/remove`: empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectRemoveResult {}

/// Params of `project/update`. Absent members are unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectUpdateParams {
    /// The project. An unknown project is `not_found`.
    pub project_id: ProjectId,
    /// New archived flag: true archives the project (it leaves what a
    /// person browses, with its sessions; nothing is deleted), false
    /// unarchives it. Setting the value the project already has succeeds
    /// and changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `project/update`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectUpdateResult {
    /// The project as it is now. When it changed, a `project.changed` event
    /// with reason `updated` follows on the server feed.
    pub project: Project,
}

/// Params of `project/reorder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectReorderParams {
    /// Projects in their new order. They take positions 0, 1, 2… in the
    /// order given; every project not listed follows them in the order it
    /// had (`project/list` order), and gets a position too. An unknown or
    /// repeated id is `invalid_params`, and nothing changes.
    pub project_ids: Vec<ProjectId>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `project/reorder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectReorderResult {
    /// Every project, archived ones included, in the new order (the order
    /// `project/list` now returns). Each project whose position changed
    /// gets a `project.changed` event with reason `reordered` on the server
    /// feed.
    pub projects: Vec<Project>,
}

/// Params of `project/browse`: suggestions for a directory being typed, for
/// example in the field that adds a project. Reads directory names on the
/// server's machine and changes nothing.
///
/// Needs the `operate` scope, the same as `project/add`: such a client can
/// already add any directory as a project and read it, so this shows it
/// nothing it could not reach. Unlike `fs/*`, which stays inside project
/// and worktree roots, it lists directory names anywhere.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectBrowseParams {
    /// What has been typed. Must be absolute or begin with `~`, the home
    /// directory of the server's user (`~` alone reads as `~/`; another
    /// user's `~name` is not supported); anything else is `invalid_params`.
    /// Empty means `~/`.
    ///
    /// Everything up to the last `/` is the directory listed; what follows
    /// is the beginning of a name, which entries must start with. It is
    /// matched ignoring case unless it has a capital letter, then exactly.
    /// Names beginning with `.` are listed only when it begins with `.`.
    /// For example `~/code/ag` lists the directories in `~/code` whose
    /// names begin with `ag`, `Ag` or `AG`, and `/srv/` every directory in
    /// `/srv` whose name does not begin with `.`.
    #[serde(default)]
    pub path: String,
    /// The most entries to return: default 50, at most 200 (a larger value
    /// reads as 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// List directories on this machine (`machine/list`). An unknown machine
    /// is `not_found`; one that is not connected is `unavailable`. Absent:
    /// this server's own machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<MachineId>,
}

/// Result of `project/browse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectBrowseResult {
    /// The directory listed: absolute, with `~` expanded, ending in `/`.
    pub directory: String,
    /// That directory's child directories (links to directories included)
    /// whose names begin with what was typed after the last `/`, sorted by
    /// name, at most `limit` of them. Empty, not an error, when the
    /// directory does not exist or cannot be read.
    pub entries: Vec<DirectoryEntry>,
    /// True when more entries matched than `limit` allowed.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub truncated: bool,
}

/// One directory `project/browse` suggests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryEntry {
    /// The entry's name, without a trailing `/`.
    pub name: String,
    /// The entry's absolute path (`directory` followed by `name`), without
    /// a trailing `/`. Compare it with a project's `root` to mark one that
    /// is already a project.
    pub path: String,
    /// True when the entry has a `.git`, so it is a git repository.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub git: bool,
}

/// Params of `project/create`: make a project from a name or from a
/// repository's URL, instead of from a directory that already exists
/// (`project/add`).
///
/// With `url`, the repository is cloned and the clone becomes the project.
/// The call is also how a client makes sure a repository is a project on a
/// machine before starting a session there, so it does not fail when the
/// work is already done:
///
/// 1. a project on that machine whose `remote.key` is the URL's is returned
///    as it is (unarchived when it was archived);
/// 2. else, when the target directory exists and is a clone of that
///    repository, it is added as a project and returned;
/// 3. else, when the target directory exists and is not empty, the call is
///    `conflict`;
/// 4. else the repository is cloned there, added and returned.
///
/// Without `url`, `name` is required: a new directory of that name is made
/// and becomes the project, with the repository `repository` asks for. A
/// directory that already exists is `conflict`.
///
/// The target directory is `directory` (or the machine's projects
/// directory) followed by the name. The call returns when the work is done,
/// which for a large clone can take minutes; callers should not give it a
/// short time limit. When `git` or `gh` fails, the call is `invalid_state`
/// with the end of what the program printed in `data.detail`, a directory
/// the call itself made is removed again, and no project is added.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectCreateParams {
    /// The new directory's name, which is also the project's display name
    /// and, for a GitHub repository, the repository's name. One path
    /// component: not empty, not `.` or `..`, no `/`, no control characters,
    /// not beginning with `-` or `.`, at most 100 bytes. For a GitHub
    /// repository only letters, digits, `.`, `-` and `_`. Anything else is
    /// `invalid_params`. Required without `url`. With `url`, absent for the
    /// last component of the URL's path, without a final `.git`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Clone this repository: any URL or path `git clone` takes. A user
    /// name and password in it are used for the clone and are not kept in
    /// the project's `remote.url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The directory the new one is made in: absolute, or beginning with
    /// `~/`. It is created when it does not exist. Absent for the machine's
    /// projects directory (`projects_dir` in the server's configuration,
    /// `~/code` by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    /// Without `url`: what backs the new project. Absent for `local`.
    /// Ignored with `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<RepositoryKind>,
    /// For a `github` repository: who can see it. Absent for `private`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<RepositoryVisibility>,
    /// Make the project on this machine (`machine/list`). An unknown
    /// machine is `not_found`; one that is not connected is `unavailable`.
    /// Absent: this server's own machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<MachineId>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

open_enum! {
    /// What backs a project made from a name.
    pub enum RepositoryKind {
        /// A git repository in the new directory and a new repository on
        /// GitHub as its `origin`, made with the `gh` program as the account
        /// it is signed in to, with one empty first commit pushed so that
        /// other machines can clone it. Needs `projects.github` in the
        /// server's capabilities; without it the call is `unsupported`.
        Github = "github",
        /// A git repository in the new directory, with no remote.
        Local = "local",
        /// A plain directory, no git repository: no checkpoints, no
        /// worktrees, and the project runs only on this machine.
        None = "none",
    }
}

open_enum! {
    /// Who can see a repository made on a hosting service.
    pub enum RepositoryVisibility {
        /// Only the account and those it invites.
        Private = "private",
        /// Anyone.
        Public = "public",
    }
}

/// Result of `project/create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectCreateResult {
    /// The project. When it was added, a `project.changed` event with
    /// reason `added` follows on the server feed.
    pub project: Project,
}
