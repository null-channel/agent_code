//! State shared by a driver's sessions ([`DriverInner`]) and by one
//! session and its running turn ([`Core`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_driver_api::EventEmitter;
use ac_llm::{Catalog, Registry};
use ac_protocol::driver::{DriverItem, Resolution};
use ac_protocol::model::{
    Capabilities, ItemBody, ItemStatus, NoticeCode, NoticeItem, NoticeLevel, PermissionMode,
    SessionConfig,
};
use ac_tools::ToolRegistry;
use ac_tools::mcp::{McpClient, McpSettings};
use tokio::sync::oneshot;

use crate::journal::{SessionLog, SessionStore};
use crate::models::ModelDiscovery;
use crate::rules::{Layer, Rule, RuleSet};
use crate::settings::{AgentDefinition, NativeSettings};
use crate::store::{Entry, RuleStore, SessionRecord};

/// What every session of one driver shares.
pub(crate) struct DriverInner {
    pub registry: Registry,
    pub catalog: Catalog,
    pub state_dir: PathBuf,
    pub agents: Vec<AgentDefinition>,
    pub sessions: SessionStore,
    pub mcp_settings: McpSettings,
    /// Directories writes to which always ask (see `rules::guard`).
    pub protected_dirs: Vec<PathBuf>,
    pub models: ModelDiscovery,
    rule_stores: tokio::sync::Mutex<HashMap<PathBuf, Arc<RuleStore>>>,
}

impl DriverInner {
    pub fn new(
        registry: Registry,
        catalog: Catalog,
        state_dir: PathBuf,
        agents: Vec<AgentDefinition>,
        mcp_settings: McpSettings,
        protected_dirs: Vec<PathBuf>,
    ) -> Self {
        Self {
            models: ModelDiscovery::new(&registry),
            registry,
            catalog,
            sessions: SessionStore::new(&state_dir),
            state_dir,
            agents,
            mcp_settings,
            protected_dirs,
            rule_stores: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    pub fn is_compatible(&self, id: &str) -> bool {
        id.split_once('/').is_some_and(|(name, _)| {
            self.registry.kind(name) == Some(ac_llm::ProviderKind::OpenAiCompatible)
        })
    }

    /// A model's context window and output limit: from its provider's most
    /// recent listing, else from the catalog.
    pub fn limits(&self, model_id: &str) -> (Option<u64>, Option<u64>) {
        let listed = self.models.limits(model_id);
        let cat = self
            .registry
            .catalog_key(model_id)
            .and_then(|k| self.catalog.get(&k));
        let ctx = listed
            .as_ref()
            .and_then(|m| m.context_window)
            .or_else(|| cat.and_then(|c| c.context_window));
        let out = listed
            .as_ref()
            .and_then(|m| m.max_output_tokens)
            .or_else(|| cat.and_then(|c| c.max_output_tokens));
        if self.is_compatible(model_id) {
            (
                ctx.or(Some(crate::models::SCOPED_CONTEXT_WINDOW)),
                out.or(Some(crate::models::SCOPED_OUTPUT_TOKENS.into())),
            )
        } else {
            (ctx, out)
        }
    }

    /// The catalog estimate for one request, in US dollars.
    pub fn cost(&self, model_id: &str, usage: &ac_llm::Usage) -> Option<f64> {
        let key = self.registry.catalog_key(model_id)?;
        self.catalog.estimate_cost(&key, usage).map(|c| c.usd)
    }

    /// The saved-rule store of a project, shared by its sessions.
    pub async fn rule_store(&self, root: &Path) -> Arc<RuleStore> {
        let mut stores = self.rule_stores.lock().await;
        if let Some(s) = stores.get(root) {
            return s.clone();
        }
        let s = Arc::new(RuleStore::open(&self.state_dir, root).await);
        stores.insert(root.to_path_buf(), s.clone());
        s
    }
}

/// A request waiting for its resolution.
pub(crate) struct Pending {
    pub tx: oneshot::Sender<Resolution>,
    /// The option ids of a permission request; `None` for a question.
    pub options: Option<Vec<String>>,
}

/// Steering input waiting for the running turn.
#[derive(Debug, Default)]
pub(crate) struct Steer {
    pub blocks: Vec<ac_llm::ContentBlock>,
    /// Set when the turn has decided to complete: steering is refused from
    /// then until the next turn starts, so none is accepted for a turn that
    /// will not read it.
    pub closed: bool,
}

/// One session's state, shared with its running turn.
pub(crate) struct Core {
    pub driver: Arc<DriverInner>,
    pub emitter: EventEmitter,
    /// Prefix of every id this open of the session hands out.
    pub nonce: String,
    pub root: PathBuf,
    pub settings: NativeSettings,
    pub system: String,
    pub agents_md: Option<String>,
    pub questions_only: bool,
    pub tools: ToolRegistry,
    pub mcp: McpClient,
    pub saved: Arc<RuleStore>,
    pub subagents: Vec<AgentDefinition>,
    pub session_rules: Mutex<Vec<Rule>>,
    pub record: Mutex<SessionRecord>,
    /// The session's log, locked for this open; `None` once closed. Held
    /// while a change is applied and written, so the record and the file
    /// see changes in one order.
    pub log: tokio::sync::Mutex<Option<SessionLog>>,
    pub pending: Mutex<HashMap<String, Pending>>,
    pub steer: Mutex<Steer>,
    pub caps: Mutex<Capabilities>,
}

/// Locks a std mutex, ignoring poisoning (the data stays usable).
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Core {
    /// A fresh id, unique for this open of the session.
    pub fn next_id(&self) -> String {
        self.emitter.next_id(&self.nonce)
    }

    pub fn config(&self) -> SessionConfig {
        lock(&self.record).config.clone()
    }

    pub fn resolve_model(&self, model: &str) -> Result<ac_llm::Resolved, ac_llm::LlmError> {
        self.settings.resolve_model(&self.driver.registry, model)
    }

    pub fn mode(&self) -> PermissionMode {
        self.config().permission_mode.unwrap_or_default()
    }

    /// Applies changes to the session record and appends them to its log.
    /// Write failures are logged: the conversation goes on in memory.
    pub async fn commit(&self, entries: Vec<Entry>) {
        let mut log = self.log.lock().await;
        let id = {
            let mut rec = lock(&self.record);
            for e in &entries {
                rec.apply(e);
            }
            rec.id.clone()
        };
        if let Some(l) = log.as_mut()
            && let Err(e) = l.append(&entries).await
        {
            tracing::error!(session = %id, "saving the session failed: {e}");
        }
    }

    /// Closes the log, releasing the session for another open.
    pub async fn close_log(&self) {
        self.log.lock().await.take();
    }

    /// The rules for a loop running in `mode` with the agent rules given;
    /// `inherited` are the agent rules of each agent that started it.
    pub async fn rule_set(
        &self,
        mode: &PermissionMode,
        inherited: &[Vec<Rule>],
        agent_rules: &[Rule],
    ) -> RuleSet {
        let saved = self.saved.rules().await;
        let session = lock(&self.session_rules).clone();
        let mut set = RuleSet::for_mode(mode, &self.root);
        set.protect(&self.driver.protected_dirs);
        let root = &self.root;
        set.push_layer(Layer::User, &self.settings.user_permissions, root);
        set.push_layer(Layer::Project, &self.settings.project_permissions, root);
        for list in inherited {
            set.push_layer(Layer::Inherited, list, root);
        }
        set.push_layer(Layer::Agent, agent_rules, root);
        set.push_layer(Layer::Saved, &saved, root);
        set.push_layer(Layer::Session, &session, root);
        set
    }

    /// Emits a notice item (started and completed at once).
    pub async fn notice(
        &self,
        parent: Option<&str>,
        level: NoticeLevel,
        code: NoticeCode,
        text: String,
    ) {
        let item = DriverItem {
            id: self.next_id(),
            parent_id: parent.map(str::to_owned),
            status: ItemStatus::Completed,
            body: ItemBody::Notice(NoticeItem { level, code, text }),
        };
        let _ = self.emitter.item_completed(item).await;
    }
}
