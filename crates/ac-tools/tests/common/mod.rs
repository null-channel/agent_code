//! A `ToolContext` for tests: a temporary workspace, a fixed permission
//! policy, recorded asks and output, and a cancellation token.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ac_tools::{Action, Permission, PermissionAsk, ToolContext};
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Allow inside the workspace, deny outside.
    Default,
    /// Allow everything, outside paths too.
    AllowAll,
    /// Deny everything.
    DenyAll,
    /// Deny one action, allow the rest inside the workspace.
    Deny(Action),
}

pub struct TestCx {
    pub dir: tempfile::TempDir,
    pub policy: Policy,
    pub asks: Mutex<Vec<PermissionAsk>>,
    pub output: Mutex<String>,
    pub cancel: CancellationToken,
}

impl TestCx {
    pub fn new() -> Self {
        Self::with_policy(Policy::Default)
    }

    pub fn with_policy(policy: Policy) -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            policy,
            asks: Mutex::new(Vec::new()),
            output: Mutex::new(String::new()),
            cancel: CancellationToken::new(),
        }
    }

    pub fn root(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path()).unwrap()
    }

    pub fn write(&self, rel: &str, content: &str) {
        let p = self.dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(rel)).unwrap()
    }

    pub fn asks(&self) -> Vec<PermissionAsk> {
        self.asks.lock().unwrap().clone()
    }

    pub fn streamed(&self) -> String {
        self.output.lock().unwrap().clone()
    }
}

#[async_trait]
impl ToolContext for TestCx {
    fn workspace_root(&self) -> &Path {
        self.dir.path()
    }

    async fn permit(&self, ask: PermissionAsk) -> Permission {
        let answer = match self.policy {
            Policy::AllowAll => Permission::Allow,
            Policy::DenyAll => Permission::Deny {
                reason: Some("test says no".to_owned()),
            },
            Policy::Default if ask.outside_workspace => Permission::deny(),
            Policy::Default => Permission::Allow,
            Policy::Deny(a) if a == ask.action => Permission::Deny {
                reason: Some("test says no".to_owned()),
            },
            Policy::Deny(_) if ask.outside_workspace => Permission::deny(),
            Policy::Deny(_) => Permission::Allow,
        };
        self.asks.lock().unwrap().push(ask);
        answer
    }

    fn output(&self, chunk: &str) {
        self.output.lock().unwrap().push_str(chunk);
    }

    fn cancellation(&self) -> CancellationToken {
        self.cancel.clone()
    }
}
