//! Nullius launchers for global, trusted and sandboxed sessions.
//!
//! Trusted project definitions override user definitions of the same ID
//! for the task tool. Protect the project's configuration against unapproved
//! edits. With a nono policy, keep the supervisor pinned and pass the same
//! definitions through the private settings hook. Untrusted repositories
//! contribute no definitions.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use super::native_worker::{Definitions, PROJECT, Worker};
use super::nono::Supervisor;
use ac_agent::NATIVE_KIND;
use ac_driver_api::Driver;
use ac_llm::Catalog;
use ac_protocol::{DriverKind, ProjectId};
use ac_server::config::nono::access::Access;
use ac_server::config::paths::PROJECT_DIR;
use ac_server::local_models::ProviderConfigs;
use ac_server::services::{ProjectDriverContext, ProjectDrivers};

use super::registry::native_agents;

type Built = (Vec<ac_agent::AgentDefinition>, Arc<dyn Driver>);

/// Native drivers made for trusted projects (see the module
/// documentation).
pub struct NativeForProjects {
    catalog: Catalog,
    state_dir: PathBuf,
    /// The user's native agent definitions.
    user: Vec<ac_agent::AgentDefinition>,
    cache: Mutex<HashMap<ProjectId, Built>>,
    providers: Arc<RwLock<ProviderConfigs>>,
    pub(super) access: HashMap<ProjectId, Arc<Access>>,
}

impl NativeForProjects {
    /// Builds drivers like the start-up one: same providers, catalog and
    /// state directory, with `user`'s definitions under the project's.
    pub fn new(
        providers: ProviderConfigs,
        catalog: Catalog,
        state_dir: PathBuf,
        user: Vec<ac_agent::AgentDefinition>,
    ) -> Self {
        Self {
            catalog,
            state_dir,
            user,
            cache: Mutex::new(HashMap::new()),
            providers: Arc::new(RwLock::new(providers)),
            access: HashMap::new(),
        }
    }

    fn definitions(&self, p: ProjectDriverContext<'_>) -> Definitions {
        let (own, bad) = native_agents(p.agent_files);
        for b in &bad {
            tracing::warn!(project = %p.project_id, "{b}");
        }
        let mut defs = self.user.clone();
        for d in own {
            match defs.iter_mut().find(|x| x.id == d.id) {
                Some(slot) => *slot = d,
                None => defs.push(d),
            }
        }
        Definitions {
            agents: defs,
            protected: Some(p.root.join(PROJECT_DIR)),
        }
    }

    fn worker(&self) -> Worker {
        Worker {
            catalog: self.catalog.clone(),
            state_dir: self.state_dir.clone(),
            definitions: Definitions {
                agents: self.user.clone(),
                protected: None,
            },
            providers: self.providers.clone(),
            supervisor: None,
        }
    }

    pub(super) fn global(&self) -> Arc<dyn Driver> {
        Arc::new(self.worker())
    }

    pub(super) fn restricted(
        &self,
        id: &ProjectId,
        supervisor: Arc<Supervisor>,
    ) -> Arc<dyn Driver> {
        Arc::new(Worker {
            supervisor: Some(supervisor),
            state_dir: self.state_dir.join("sandbox").join(id.as_str()),
            ..self.worker()
        })
    }
}

impl ac_server::local_models::ModelDrivers for NativeForProjects {
    fn kind(&self) -> DriverKind {
        DriverKind::from(NATIVE_KIND)
    }

    fn prompt_model(&self) -> ac_protocol::model::ConfigOption {
        ac_agent::config::prompt_model()
    }

    fn tools(&self) -> Vec<String> {
        ac_agent::builtin_tool_names()
    }

    fn reload(&self, providers: ProviderConfigs) -> Arc<dyn Driver> {
        *self
            .providers
            .write()
            .unwrap_or_else(PoisonError::into_inner) = providers;
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.global()
    }
}

impl ProjectDrivers for NativeForProjects {
    fn access(&self, kind: &DriverKind, id: &ProjectId) -> Option<Arc<Access>> {
        (kind == &ac_server::local_models::ModelDrivers::kind(self))
            .then(|| self.access.get(id).cloned())
            .flatten()
    }

    fn restricted_settings(
        &self,
        kind: &DriverKind,
        p: ProjectDriverContext<'_>,
    ) -> Option<(&'static str, serde_json::Value)> {
        (kind.as_str() == NATIVE_KIND).then(|| (PROJECT, serde_json::json!(self.definitions(p))))
    }

    fn driver(&self, kind: &DriverKind, p: ProjectDriverContext<'_>) -> Option<Arc<dyn Driver>> {
        if kind.as_str() != NATIVE_KIND {
            return None;
        }
        let definitions = self.definitions(p);
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((was, driver)) = cache.get(p.project_id)
            && *was == definitions.agents
        {
            return Some(driver.clone());
        }
        let driver: Arc<dyn Driver> = Arc::new(Worker {
            definitions: definitions.clone(),
            ..self.worker()
        });
        cache.insert(p.project_id.clone(), (definitions.agents, driver.clone()));
        Some(driver)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use ac_server::config::AgentFile;
    use ac_server::config::agent_file::parse;

    use super::*;

    fn file(id: &str, text: &str) -> AgentFile {
        let path = format!(".agentcode/agents/{id}.md");
        parse(id, Path::new(&path), text, &BTreeMap::new()).unwrap()
    }

    #[test]
    fn a_project_with_native_definitions_gets_its_own_driver_rebuilt_on_change() {
        let dir = tempfile::tempdir().unwrap();
        let made = NativeForProjects::new(
            ProviderConfigs::new(),
            Catalog::bundled().unwrap(),
            dir.path().to_path_buf(),
            Vec::new(),
        );
        let id = ProjectId::generate();
        let native = DriverKind::from(NATIVE_KIND);
        let sub = file(
            "scout",
            "---\ndriver: native\nmode: subagent\ndescription: Looks around.\n---\nLook.\n",
        );
        let other = file("plain", "---\ndriver: mock\n---\n");
        let ask = |kind: &DriverKind, files: &[AgentFile]| {
            made.driver(
                kind,
                ProjectDriverContext {
                    project_id: &id,
                    root: dir.path(),
                    agent_files: files,
                },
            )
        };
        let files = vec![sub, other];
        let first = ask(&native, &files).unwrap();
        assert_eq!(first.descriptor().kind, native);
        // Unchanged: the same driver, so agents keep their probes.
        let again = ask(&native, &files).unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        // Another kind: the registered driver.
        assert!(ask(&DriverKind::from("mock"), &files).is_none());
        // No native definitions: still one of its own, which keeps the
        // project's `.agentcode/` protected.
        let bare = ask(&native, &[]).unwrap();
        assert!(!Arc::ptr_eq(&first, &bare));
        // Changed: rebuilt.
        let changed = file(
            "scout",
            "---\ndriver: native\nmode: subagent\ndescription: Looks harder.\n---\nLook.\n",
        );
        let rebuilt = ask(&native, &[changed]).unwrap();
        assert!(!Arc::ptr_eq(&first, &rebuilt));
    }
}
