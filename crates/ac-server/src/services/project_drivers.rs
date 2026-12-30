//! [`ProjectDrivers`]: drivers made for one trusted project.
//!
//! Most drivers take everything an agent needs at `open` (settings, system
//! prompt, MCP servers). A driver that is also built with data from
//! configuration, such as the list of agent definitions a native loop's
//! `task` tool may run as subagents, would not see a trusted project's own
//! definitions. The command-line program, which builds the drivers, can
//! implement this seam to hand the server a driver built for one project;
//! the server then uses it for that project's sessions of that driver kind.
//! Nothing here compares driver names: the implementation decides which
//! kinds it rebuilds.

use std::path::Path;
use std::sync::Arc;

use ac_driver_api::Driver;
use ac_protocol::{DriverKind, ProjectId};

use crate::config::AgentFile;

/// What a [`ProjectDrivers`] implementation is told about a project.
#[derive(Debug, Clone, Copy)]
pub struct ProjectDriverContext<'a> {
    /// The project.
    pub project_id: &'a ProjectId,
    /// Its root directory.
    pub root: &'a Path,
    /// The agent files its `.agentcode/agents/` defines that loaded. Their
    /// `path` is relative to the root.
    pub agent_files: &'a [AgentFile],
}

/// Drivers made for one trusted project (see the module documentation).
pub trait ProjectDrivers: Send + Sync {
    /// The daemon-owned sandbox policy, for drivers supporting explicit access requests.
    fn access(
        &self,
        _kind: &DriverKind,
        _project: &ProjectId,
    ) -> Option<Arc<crate::config::nono::access::Access>> {
        None
    }

    /// Attach trusted project data without replacing the policy's pinned driver.
    /// For an untrusted repository the context contains no agent files.
    fn restricted_settings(
        &self,
        _kind: &DriverKind,
        _project: ProjectDriverContext<'_>,
    ) -> Option<(&'static str, serde_json::Value)> {
        None
    }

    /// The driver to use for `kind` in this trusted project instead of the
    /// registered one, or `None` to use the registered one. Called each
    /// time the project's agents are worked out; return the same driver
    /// (the same `Arc`) while what it is built from is unchanged, so the
    /// project's agents keep their probe results.
    fn driver(
        &self,
        kind: &DriverKind,
        project: ProjectDriverContext<'_>,
    ) -> Option<Arc<dyn Driver>>;
}
