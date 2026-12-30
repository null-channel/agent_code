//! Per-project agents: what a trusted project's own `.agentcode/` files add
//! to the server's agents, for that project only.
//!
//! User nono policies apply regardless of project trust. An untrusted
//! project sees only eligible server agents and its files are
//! never read for it (only `project/config` reads them, to preview). For a
//! trusted project the files are read again each time its agents are worked
//! out, so a change is picked up without a restart; entries whose definition
//! did not change are reused, keeping their probe results. A session keeps
//! the entry it opened its driver session with until that driver session
//! closes.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use ac_driver_api::{Driver, DriverRegistry};
use ac_protocol::driver::McpServer;
use ac_protocol::model::Project;
use ac_protocol::{AgentId, DriverKind, ProjectId};

use super::agents::{AgentEntry, Agents};
use super::repair::RepairGate;
use super::trust::ConfigWatch;
use crate::config::project_agents::{ProjectAgent, with_project_mcp};
use crate::config::{
    AgentDefinition, AgentFile, ConfigDigest, PermissionRule, ProjectConfig, ProjectFileLimits,
    has_project_config, project_config_digest, project_config_stamp, read_project,
    resolve_project_agents,
};
use crate::services::{ProjectDriverContext, ProjectDrivers};

/// The agents as one project sees them.
pub(crate) struct ProjectView {
    /// The server's agents as they run in this project.
    pub global: Vec<Arc<AgentEntry>>,
    /// The agents the project's own files define (none unless trusted).
    pub project: Vec<Arc<AgentEntry>>,
}

impl ProjectView {
    /// In `agent/list` order: the server's agents, each replaced by the
    /// project's agent with the same id, then the project's new ones.
    pub(crate) fn list(&self) -> Vec<Arc<AgentEntry>> {
        let mut out: Vec<Arc<AgentEntry>> = self
            .global
            .iter()
            .map(|g| self.project_agent(&g.def.id).unwrap_or_else(|| g.clone()))
            .collect();
        for p in &self.project {
            if !out.iter().any(|e| e.def.id == p.def.id) {
                out.push(p.clone());
            }
        }
        out
    }

    /// The project's own agent `id`.
    pub(crate) fn project_agent(&self, id: &AgentId) -> Option<Arc<AgentEntry>> {
        self.project.iter().find(|e| e.def.id == *id).cloned()
    }

    /// The server's agent `id`, as it runs in this project.
    pub(crate) fn global_agent(&self, id: &AgentId) -> Option<Arc<AgentEntry>> {
        self.global.iter().find(|e| e.def.id == *id).cloned()
    }
}

/// A user-imposed policy is independent of trust in the repository.
pub(crate) struct Restricted {
    pub drivers: DriverRegistry,
    pub policy: crate::config::nono::Policy,
}

impl Restricted {
    pub fn driver(&self, def: &AgentDefinition) -> Option<Arc<dyn Driver>> {
        if self
            .policy
            .agents
            .as_ref()
            .is_some_and(|ids| !ids.contains(&def.id.0))
        {
            return None;
        }
        self.drivers.get(def.driver.as_str())
    }
}

/// What the server knows to work out a project's agents.
pub(crate) struct ProjectAgents {
    registry: DriverRegistry,
    pub restricted: BTreeMap<ProjectId, Restricted>,
    user_mcp: BTreeMap<String, McpServer>,
    rule_enforcing: Vec<DriverKind>,
    drivers: Option<Arc<dyn ProjectDrivers>>,
    limits: ProjectFileLimits,
    /// Entries made for each project (a trusted one's, and the server's
    /// agents probed in its root), reused while unchanged.
    cache: Mutex<HashMap<ProjectId, Vec<Arc<AgentEntry>>>>,
    /// What each running turn started with (see [`super::trust`]).
    watch: ConfigWatch,
    /// The user's permission rules, for sessions on rule-enforcing drivers.
    user_rules: Vec<PermissionRule>,
    /// Start-up repair, which a project's configuration waits for.
    repair: Option<Arc<RepairGate>>,
}

/// A project's files as read, with the agents they define over the
/// server's.
pub(crate) struct ProjectRead {
    pub config: ProjectConfig,
    pub agents: Vec<ProjectAgent>,
}

impl ProjectAgents {
    pub(crate) fn new(
        registry: DriverRegistry,
        user_mcp: BTreeMap<String, McpServer>,
        rule_enforcing: Vec<DriverKind>,
        drivers: Option<Arc<dyn ProjectDrivers>>,
        restricted: BTreeMap<ProjectId, Restricted>,
        limits: ProjectFileLimits,
    ) -> Self {
        Self {
            registry,
            restricted,
            user_mcp,
            rule_enforcing,
            drivers,
            limits,
            cache: Mutex::new(HashMap::new()),
            watch: ConfigWatch::default(),
            user_rules: Vec::new(),
            repair: None,
        }
    }

    /// Sets the user's permission rules.
    pub(crate) fn with_user_rules(mut self, rules: Vec<PermissionRule>) -> Self {
        self.user_rules = rules;
        self
    }

    /// Sets the start-up repair to wait for.
    pub(crate) fn with_repair(mut self, repair: Arc<RepairGate>) -> Self {
        self.repair = Some(repair);
        self
    }

    /// Waits until start-up repair is done with the project's interrupted
    /// turns (its trust and files are settled then).
    pub(crate) async fn wait_repaired(&self, project: &ProjectId) {
        if let Some(r) = &self.repair {
            r.wait_project(project).await;
        }
    }

    /// The running turns' baselines.
    pub(crate) fn watch(&self) -> &ConfigWatch {
        &self.watch
    }

    /// True when drivers of this kind enforce permission rules (and take
    /// the user's and the project's as settings).
    pub(crate) fn enforces_rules(&self, kind: &DriverKind) -> bool {
        self.rule_enforcing.contains(kind)
    }

    /// The user's permission rules.
    pub(crate) fn user_rules(&self) -> &[PermissionRule] {
        &self.user_rules
    }

    /// The user's and the project's permission rules for a session in
    /// `project`: the project's only while it is trusted (as `project`
    /// says; pass it as stored now) and its files did not change under a
    /// running turn.
    pub(crate) async fn rule_layers(
        &self,
        project: &Project,
    ) -> (Vec<PermissionRule>, Vec<PermissionRule>) {
        let user = self.user_rules.clone();
        if !project.trusted || self.changed_under_turn(project).await {
            return (user, Vec::new());
        }
        let root = project.root.clone();
        let limits = self.limits;
        let mcp = self.user_mcp.clone();
        let config =
            tokio::task::spawn_blocking(move || read_project(Path::new(&root), limits, &mcp))
                .await
                .unwrap_or_default();
        if self.changed_under_turn(project).await {
            return (user, Vec::new());
        }
        (user, config.permissions)
    }

    /// Reads a project's files like [`Self::read`], with the digest of
    /// exactly what was read. The files are stamped (content, inodes and
    /// change times, [`project_config_stamp`]) before the digest and after
    /// the read, and read again (up to three times) while they change
    /// underneath: equal stamps mean nothing was written between, not even
    /// a change undone again, which comparing digests alone would miss.
    /// `None` when they never held still.
    pub(crate) async fn read_with_digest(
        &self,
        agents: &Agents,
        root: &str,
    ) -> Option<(ProjectRead, ConfigDigest)> {
        for _ in 0..3 {
            let before = self.stamp(root).await?;
            let digest = self.digest(root).await;
            let read = self.read(agents, root).await;
            if self.stamp(root).await? == before {
                return Some((read, digest));
            }
        }
        None
    }

    /// [`project_config_stamp`] on a blocking thread; `None` when it
    /// cannot be worked out.
    async fn stamp(&self, root: &str) -> Option<ConfigDigest> {
        let root = root.to_owned();
        let limits = self.limits;
        tokio::task::spawn_blocking(move || project_config_stamp(Path::new(&root), limits))
            .await
            .ok()
    }

    /// The digest of the project's own configuration files under `root`
    /// (on a blocking thread). When it cannot be worked out, a value no
    /// files produce, so a comparison fails closed.
    pub(crate) async fn digest(&self, root: &str) -> ConfigDigest {
        let root = root.to_owned();
        let limits = self.limits;
        tokio::task::spawn_blocking(move || project_config_digest(Path::new(&root), limits))
            .await
            .unwrap_or([0xff; 32])
    }

    /// The user's MCP servers, by name.
    pub(crate) fn user_mcp(&self) -> &BTreeMap<String, McpServer> {
        &self.user_mcp
    }

    /// True when a driver of this kind is registered.
    pub(crate) fn known_driver(&self, kind: &DriverKind) -> bool {
        self.registry.get(kind.as_str()).is_some()
    }

    /// Reads a project's files (on a blocking thread) and resolves the
    /// agents they define; files that cannot become an agent are marked.
    pub(crate) async fn read(&self, agents: &Agents, root: &str) -> ProjectRead {
        let root = root.to_owned();
        let limits = self.limits;
        let mcp = self.user_mcp.clone();
        let mut config =
            tokio::task::spawn_blocking(move || read_project(Path::new(&root), limits, &mcp))
                .await
                .unwrap_or_default();
        let global: Vec<AgentDefinition> = agents.all().iter().map(|e| e.def.clone()).collect();
        let (mut resolved, bad) = resolve_project_agents(&config, &global, &self.rule_enforcing);
        // A trusted project may define additional agents, but must not
        // silently route a provider-scoped agent to another server.
        resolved.retain(|agent| {
            let protected = global
                .iter()
                .any(|d| d.id == agent.def.id && agents.provider_scoped(d));
            if protected {
                config.file_problem(
                    &agent.file,
                    format!(
                        "agent `{}` is pinned to a user-configured model server",
                        agent.def.id
                    ),
                );
            }
            !protected
        });
        for (rel, reason) in bad {
            config.file_problem(&rel, reason);
        }
        ProjectRead {
            config,
            agents: resolved,
        }
    }

    /// The agents as `project` sees them: the server's alone unless the
    /// project is trusted.
    pub(crate) async fn view(&self, agents: &Agents, project: &Project) -> ProjectView {
        if !project.trusted {
            return self.build(agents, project, None);
        }
        // A turn running in the project changed its files: they are not
        // loaded (the turn suspends trust when it ends). Checked before and
        // after reading: what could still slip through is a change made
        // and undone again within the read itself.
        if self.changed_under_turn(project).await {
            return self.build(agents, project, None);
        }
        let read = self.read(agents, &project.root).await;
        if self.changed_under_turn(project).await {
            return self.build(agents, project, None);
        }
        self.build(agents, project, Some(&read))
    }

    /// True when a turn running in the project, while it was trusted, saw
    /// the project's own files change.
    async fn changed_under_turn(&self, project: &Project) -> bool {
        if !self.watch.watching(&project.id) {
            return false;
        }
        let now = self.digest(&project.root).await;
        let changed = self.watch.changed_under_turn(&project.id, &now);
        if changed {
            tracing::warn!(
                project = %project.id,
                "the project's own configuration changed during a turn; not loading it"
            );
        }
        changed
    }

    /// Forgets the entries made for a project (after trust is withdrawn).
    pub(crate) fn forget(&self, project: &ProjectId) {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(project);
    }

    pub(crate) fn access(
        &self,
        kind: &DriverKind,
        project: &ProjectId,
    ) -> Option<Arc<crate::config::nono::access::Access>> {
        self.restricted.get(project)?;
        self.drivers.as_ref()?.access(kind, project)
    }

    /// Policy drivers survive provider edits. Drop their cached model lists.
    pub(crate) fn forget_probes(&self, kind: &DriverKind) {
        for entries in self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values_mut()
        {
            entries.retain(|entry| entry.def.driver != *kind);
        }
    }

    fn build(&self, agents: &Agents, project: &Project, read: Option<&ProjectRead>) -> ProjectView {
        let restricted = self.restricted.get(&project.id);
        let trusted = read.is_some();
        let empty = ProjectRead {
            config: ProjectConfig::default(),
            agents: Vec::new(),
        };
        let read = read.unwrap_or(&empty);
        let loaded: Vec<AgentFile> = read
            .config
            .agent_files
            .iter()
            .filter(|f| {
                read.config
                    .files
                    .iter()
                    .any(|x| x.path == f.rel && x.problem.is_none())
            })
            .map(|f| f.file.clone())
            .collect();
        let ctx = ProjectDriverContext {
            project_id: &project.id,
            root: Path::new(&project.root),
            agent_files: &loaded,
        };
        // Drivers made for this project, asked once per kind.
        let mut made: HashMap<DriverKind, Option<Arc<dyn Driver>>> = HashMap::new();
        let mut made_for = |kind: &DriverKind| -> Option<Arc<dyn Driver>> {
            if !trusted {
                return None;
            }
            made.entry(kind.clone())
                .or_insert_with(|| self.drivers.as_ref().and_then(|d| d.driver(kind, ctx)))
                .clone()
        };
        // (the project's own agent, depends on the project's configuration,
        // definition, driver)
        let mut plan: Vec<(bool, bool, AgentDefinition, Arc<dyn Driver>)> = Vec::new();
        let mut global_plain: Vec<Option<Arc<AgentEntry>>> = Vec::new();
        for e in agents.all() {
            if !trusted && restricted.is_none() && !e.needs_directory() {
                global_plain.push(Some(e));
                continue;
            }
            let def = with_project_mcp(&e.def, &read.config.mcp);
            if let Some(policy) = restricted {
                if let Some(driver) = policy.driver(&def) {
                    global_plain.push(None);
                    plan.push((false, def != e.def, def, driver));
                }
                continue;
            }
            let own = made_for(&e.def.driver);
            let unchanged = def == e.def && own.is_none();
            if unchanged && !e.needs_directory() {
                global_plain.push(Some(e.clone()));
            } else {
                // Changed by the project, or with a relative command line
                // (a program found in the directory): as it runs here.
                global_plain.push(None);
                plan.push((
                    false,
                    !unchanged,
                    def,
                    own.unwrap_or_else(|| e.driver.clone()),
                ));
            }
        }
        for a in &read.agents {
            let driver = match restricted {
                Some(policy) => policy.driver(&a.def),
                None => {
                    made_for(&a.def.driver).or_else(|| self.registry.get(a.def.driver.as_str()))
                }
            };
            if let Some(driver) = driver {
                plan.push((true, true, a.def.clone(), driver));
            }
        }
        // Keep policy drivers pinned. Supply trusted definitions as private
        // settings, replacing any file-supplied value even when untrusted.
        if restricted.is_some()
            && let Some(factory) = &self.drivers
        {
            let mut settings = HashMap::new();
            for (_, depends, def, _) in &mut plan {
                let extra = settings
                    .entry(&def.driver)
                    .or_insert_with(|| factory.restricted_settings(&def.driver, ctx));
                if let Some((key, value)) = extra {
                    def.settings.insert((*key).into(), value.clone());
                    *depends |= trusted;
                }
            }
        }
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let old = cache.remove(&project.id).unwrap_or_default();
        let mut kept: Vec<Arc<AgentEntry>> = Vec::new();
        let mut scoped_global = Vec::new();
        let mut own = Vec::new();
        for (is_project, depends, def, driver) in plan {
            let entry = old
                .iter()
                .find(|e| e.def == def && Arc::ptr_eq(&e.driver, &driver))
                .cloned()
                .unwrap_or_else(|| {
                    // Probed in the project's root, as it runs there.
                    let scope = depends.then(|| project.id.clone());
                    Arc::new(AgentEntry::new(def, driver, scope).with_cwd(project.root.clone()))
                });
            kept.push(entry.clone());
            if is_project {
                own.push(entry);
            } else {
                scoped_global.push(entry);
            }
        }
        cache.insert(project.id.clone(), kept);
        drop(cache);
        let mut scoped_global = scoped_global.into_iter();
        let global = global_plain
            .into_iter()
            .filter_map(|g| g.or_else(|| scoped_global.next()))
            .collect();
        ProjectView {
            global,
            project: own,
        }
    }
}

/// `projects` with `local_config` and `remote` worked out from their roots
/// (on a blocking thread). Neither is stored. The remote is cached while
/// the repository's configuration file is unchanged, so this stays quick
/// with many projects. A project relayed from another machine keeps what
/// that machine said.
pub(crate) async fn with_local_config(projects: Vec<Project>) -> Vec<Project> {
    let fallback = projects.clone();
    tokio::task::spawn_blocking(move || {
        projects
            .into_iter()
            .map(|mut p| {
                p.local_config = has_project_config(Path::new(&p.root));
                if p.machine_id.is_none() {
                    p.remote = crate::services::remote::project_remote(&p.root);
                }
                p
            })
            .collect()
    })
    .await
    .unwrap_or(fallback)
}

/// One project with `local_config` worked out.
pub(crate) async fn one_with_local_config(project: Project) -> Project {
    let fallback = project.clone();
    with_local_config(vec![project])
        .await
        .pop()
        .unwrap_or(fallback)
}
