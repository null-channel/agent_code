//! The native loop for a trusted project.
//!
//! The native driver is built with the list of agent definitions its `task`
//! tool may run as subagents. The server hands each session its own
//! settings and system prompt at `open`, but not that list, so a project's
//! subagent definitions would be unknown to the driver built at start-up.
//! For a trusted project this builds a native driver of its own, with the
//! user's definitions and the project's native ones (a project's definition
//! takes the place of the user's with the same id), and gives it to the
//! server through [`ProjectDrivers`]; the server only asks for trusted
//! projects. It is rebuilt when the project's definitions change; sessions
//! already open keep the one they opened on.
//!
//! The project's driver also never writes to the project's own
//! `.agentcode/` directory without asking, as for the user's configuration
//! directory: a trusted project's files are loaded again as they change, so
//! an agent that could rewrite them unasked could widen its own rules.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use ac_agent::{NATIVE_KIND, NativeDriver, NativeDriverConfig};
use ac_driver_api::Driver;
use ac_llm::{Catalog, Registry};
use ac_protocol::{DriverKind, ProjectId};
use ac_server::config::paths::PROJECT_DIR;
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
    cache: Mutex<ProjectCache>,
}

struct ProjectCache {
    providers: Registry,
    built: HashMap<ProjectId, Built>,
}

impl NativeForProjects {
    /// Builds drivers like the start-up one: same providers, catalog and
    /// state directory, with `user`'s definitions under the project's.
    pub fn new(
        providers: Registry,
        catalog: Catalog,
        state_dir: PathBuf,
        user: Vec<ac_agent::AgentDefinition>,
    ) -> Self {
        Self {
            catalog,
            state_dir,
            user,
            cache: Mutex::new(ProjectCache {
                providers,
                built: HashMap::new(),
            }),
        }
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

    fn reload(&self, providers: Registry) -> Arc<dyn Driver> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.providers = providers.clone();
        cache.built.clear();
        Arc::new(NativeDriver::new(NativeDriverConfig::new(
            providers,
            self.catalog.clone(),
            self.state_dir.clone(),
            self.user.clone(),
        )))
    }
}

impl ProjectDrivers for NativeForProjects {
    fn driver(&self, kind: &DriverKind, p: ProjectDriverContext<'_>) -> Option<Arc<dyn Driver>> {
        if kind.as_str() != NATIVE_KIND {
            return None;
        }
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
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((was, driver)) = cache.built.get(p.project_id)
            && *was == defs
        {
            return Some(driver.clone());
        }
        let mut config = NativeDriverConfig::new(
            cache.providers.clone(),
            self.catalog.clone(),
            self.state_dir.clone(),
            defs.clone(),
        );
        config.protected_dirs.push(p.root.join(PROJECT_DIR));
        let driver: Arc<dyn Driver> = Arc::new(NativeDriver::new(config));
        cache
            .built
            .insert(p.project_id.clone(), (defs, driver.clone()));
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
            Registry::new(),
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
