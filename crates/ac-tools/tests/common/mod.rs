//! A `ToolContext` for tests: a temporary workspace, a fixed permission
//! policy, recorded asks and output, and a cancellation token.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ac_tools::{Action, Check, Permission, PermissionAsk, RuleCheck, ToolContext};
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
    /// Paths (relative to the workspace) the read rules deny: a path
    /// starting with one is denied.
    pub read_denied: Vec<String>,
    /// Refuse fetches to private hosts (as the rule engine does).
    pub refuse_private: bool,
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
            read_denied: Vec::new(),
            refuse_private: false,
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

/// The test policy as a rule check: paths outside the workspace ask, the
/// `read_denied` prefixes are denied, and the policy decides the rest.
#[derive(Clone)]
pub struct TestRules {
    root: PathBuf,
    policy: Policy,
    read_denied: Vec<String>,
}

impl TestRules {
    fn read_denied(&self, action: Action, resource: &str) -> bool {
        action == Action::Read
            && Path::new(resource)
                .strip_prefix(&self.root)
                .is_ok_and(|rel| {
                    self.read_denied
                        .iter()
                        .any(|d| rel.to_string_lossy().starts_with(d.as_str()))
                })
    }
}

impl RuleCheck for TestRules {
    fn check(&self, action: Action, resource: &str) -> Check {
        if self.read_denied(action, resource) {
            return Check::Deny;
        }
        let outside = matches!(action, Action::Read | Action::Edit)
            && !Path::new(resource).starts_with(&self.root);
        match self.policy {
            Policy::AllowAll => Check::Allow,
            Policy::DenyAll => Check::Deny,
            Policy::Deny(a) if a == action => Check::Deny,
            _ if outside => Check::Ask,
            _ => Check::Allow,
        }
    }
}

impl TestCx {
    pub fn rule_check(&self) -> TestRules {
        TestRules {
            root: self.root(),
            policy: self.policy,
            read_denied: self.read_denied.clone(),
        }
    }
}

#[async_trait]
impl ToolContext for TestCx {
    fn workspace_root(&self) -> &Path {
        self.dir.path()
    }

    async fn permit(&self, ask: PermissionAsk) -> Permission {
        let denied = self.rule_check().read_denied(ask.action, &ask.resource);
        let answer = match self.policy {
            _ if denied => Permission::Deny {
                reason: Some("a rule forbids it".to_owned()),
            },
            _ if self.refuse_private && ask.private_network => Permission::Deny {
                reason: Some("private address".to_owned()),
            },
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

    async fn rules(&self) -> Arc<dyn RuleCheck> {
        Arc::new(self.rule_check())
    }

    fn output(&self, chunk: &str) {
        self.output.lock().unwrap().push_str(chunk);
    }

    fn cancellation(&self) -> CancellationToken {
        self.cancel.clone()
    }
}
