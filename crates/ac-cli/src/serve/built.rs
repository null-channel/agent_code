//! A driver whose program must be built before it can run (the Claude
//! bridge's JavaScript). While the file is missing, probes report the agent
//! as not installed and opening a session fails, both saying exactly that
//! and how to build it, instead of passing on Node's module-not-found
//! output. An agent that names its own `command` is not affected.

use std::sync::Arc;

use ac_driver_api::protocol::{DriverError, DriverProbeParams, OpenParams, ProbeReport};
use ac_driver_api::{Driver, DriverHost, DriverSession, EventSender};
use ac_driver_ext::SETTINGS_COMMAND;
use ac_protocol::driver::DriverDescriptor;
use async_trait::async_trait;
use serde_json::{Map, Value};

use crate::claude::ClaudeBridge;

/// Wraps a driver that runs the bridge.
pub struct NeedsBuild {
    inner: Arc<dyn Driver>,
    bridge: ClaudeBridge,
}

impl NeedsBuild {
    /// Checks for `bridge`'s main file before every probe and open of
    /// `inner`.
    pub fn new(inner: Arc<dyn Driver>, bridge: ClaudeBridge) -> Self {
        Self { inner, bridge }
    }

    /// Why the agent cannot run, when it uses the default command and the
    /// file is missing.
    fn missing(&self, settings: &Map<String, Value>) -> Option<String> {
        if settings.get(SETTINGS_COMMAND).is_some_and(|c| !c.is_null()) {
            return None;
        }
        self.bridge.missing()
    }
}

#[async_trait]
impl Driver for NeedsBuild {
    fn descriptor(&self) -> DriverDescriptor {
        self.inner.descriptor()
    }

    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        match self.missing(&params.agent_settings) {
            Some(message) => ProbeReport {
                installed: false,
                message: Some(message),
                ..ProbeReport::default()
            },
            None => self.inner.probe(params).await,
        }
    }

    async fn open(
        &self,
        params: OpenParams,
        host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        if let Some(message) = self.missing(&params.agent_settings) {
            return Err(DriverError::NotInstalled { message });
        }
        self.inner.open(params, host, events).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ac_driver_api::MockDriver;

    fn bridge(main: std::path::PathBuf) -> ClaudeBridge {
        ClaudeBridge {
            node: "node".into(),
            found: main.is_file(),
            main,
            source: "test",
        }
    }

    #[tokio::test]
    async fn a_missing_bridge_says_how_to_build_it_until_it_exists() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("dist/main.mjs");
        let d = NeedsBuild::new(Arc::new(MockDriver::new()), bridge(main.clone()));
        let params = DriverProbeParams {
            agent_id: "a".into(),
            agent_settings: Map::new(),
            cwd: None,
        };
        let r = d.probe(&params).await;
        assert!(!r.installed);
        let m = r.message.unwrap();
        assert!(m.contains("`just build`"), "{m}");
        assert!(m.contains(&main.display().to_string()), "{m}");

        // Built while running: the real probe answers.
        std::fs::create_dir_all(main.parent().unwrap()).unwrap();
        std::fs::write(&main, "").unwrap();
        assert!(d.probe(&params).await.installed);
    }

    #[tokio::test]
    async fn an_agent_with_its_own_command_is_not_checked() {
        let dir = tempfile::tempdir().unwrap();
        let d = NeedsBuild::new(
            Arc::new(MockDriver::new()),
            bridge(dir.path().join("nope.mjs")),
        );
        let mut settings = Map::new();
        settings.insert(SETTINGS_COMMAND.into(), serde_json::json!(["my-driver"]));
        let params = DriverProbeParams {
            agent_id: "x".into(),
            agent_settings: settings,
            cwd: None,
        };
        assert!(d.probe(&params).await.installed);
    }
}
