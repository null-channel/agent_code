//! [`NativeDriver`]: the native loop behind the [`Driver`] interface.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ac_driver_api::{Driver, DriverSession, EventEmitter, EventSender, host::DriverHost};
use ac_llm::{Catalog, Registry};
use ac_protocol::driver::{
    DriverDescriptor, DriverError, DriverProbeParams, McpServer, OpenParams, ProbeReport,
    ReadyEvent,
};
use ac_protocol::ids::DriverKind;
use ac_protocol::model::{NoticeCode, NoticeLevel, PermissionMode, SessionConfig};
use ac_tools::mcp::{McpClient, McpSettings};
use ac_tools::{ToolRegistry, builtin::builtin_tools};
use async_trait::async_trait;

use crate::config::{self, capabilities, check_mode, parse_effort};
use crate::core::{Core, DriverInner, Steer};
use crate::journal::{OpenError, SessionLog};
use crate::prompt::{read_agents_md, system_prompt};
use crate::rules::{canonical_root, validate};
use crate::session::NativeSession;
use crate::settings::{AgentDefinition, NativeSettings};
use crate::store::{Entry, RuleStore, SessionRecord, TokenData};

/// The driver kind, as written in config (`driver = "native"`).
pub const NATIVE_KIND: &str = "native";

/// What the command-line program builds a [`NativeDriver`] from.
pub struct NativeDriverConfig {
    /// The configured model providers.
    pub registry: Registry,
    /// The model catalog (context sizes and prices).
    pub catalog: Catalog,
    /// Where session histories and saved rules are kept.
    pub state_dir: PathBuf,
    /// Every native agent definition; those marked `subagent` or `all` can
    /// be run by the `task` tool.
    pub agents: Vec<AgentDefinition>,
    /// Timeouts for MCP servers.
    pub mcp: McpSettings,
    /// Directories the agent never writes to without asking, in any mode but
    /// `full_access` (see [`crate::rules::guard`]). [`NativeDriverConfig::new`]
    /// fills in the state directory and the user's agentcode config
    /// directory (`$XDG_CONFIG_HOME/agentcode` or `~/.config/agentcode`).
    pub protected_dirs: Vec<PathBuf>,
    /// The daemon supports interactive sandbox access requests.
    pub request_access: bool,
}

impl NativeDriverConfig {
    /// A configuration with default MCP timeouts.
    pub fn new(
        registry: Registry,
        catalog: Catalog,
        state_dir: PathBuf,
        agents: Vec<AgentDefinition>,
    ) -> Self {
        let mut protected_dirs = vec![state_dir.clone()];
        protected_dirs.extend(user_config_dir());
        Self {
            registry,
            catalog,
            state_dir,
            agents,
            mcp: McpSettings::default(),
            protected_dirs,
            request_access: false,
        }
    }
}

/// The user's agentcode config directory, as the server finds it.
fn user_config_dir() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    var("XDG_CONFIG_HOME")
        .filter(|p| p.is_absolute())
        .or_else(|| var("HOME").map(|h| h.join(".config")))
        .map(|p| p.join("agentcode"))
}

/// Each directory as given and, when it exists, canonicalised (rules see
/// resolved paths).
fn with_canonical(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in dirs {
        if let Ok(c) = std::fs::canonicalize(&d)
            && c != d
        {
            out.push(c);
        }
        out.push(d);
    }
    out
}

/// The native agent loop as a driver of kind `native`.
pub struct NativeDriver {
    inner: Arc<DriverInner>,
}

impl std::fmt::Debug for NativeDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeDriver")
            .field("state_dir", &self.inner.state_dir)
            .finish_non_exhaustive()
    }
}

fn questions_only(config: &SessionConfig) -> bool {
    config
        .permission_mode
        .as_ref()
        .is_some_and(|m| m.as_str() == "questions")
}

fn invalid(message: impl Into<String>) -> DriverError {
    DriverError::InvalidParams {
        message: message.into(),
    }
}

fn open_error(e: OpenError) -> DriverError {
    match e {
        OpenError::Busy(id) => DriverError::InvalidState {
            message: format!(
                "native session `{id}` is already open; close it before opening it again"
            ),
        },
        OpenError::NotFound(id) => DriverError::NotFound {
            message: format!("no saved native session `{id}`"),
        },
        OpenError::Io(e) => DriverError::Other {
            code: "internal".into(),
            message: format!("reading the session: {e}"),
        },
    }
}

/// Everything `open` resolves before it starts anything.
struct Prepared {
    settings: NativeSettings,
    record: SessionRecord,
    /// The session's log, locked for this open.
    log: SessionLog,
    /// The resumed session's configuration, when this open changed it.
    config_changed: Option<SessionConfig>,
    root: PathBuf,
    servers: Vec<McpServer>,
    subagents: Vec<AgentDefinition>,
}

impl NativeDriver {
    /// Builds the driver.
    pub fn new(config: NativeDriverConfig) -> Self {
        Self {
            inner: Arc::new(DriverInner::new(
                config.registry,
                config.catalog,
                config.state_dir,
                config.agents,
                config.mcp,
                with_canonical(config.protected_dirs),
                config.request_access,
            )),
        }
    }

    /// The session configuration for a new or resumed session, checked.
    fn resolve_config(
        &self,
        settings: &NativeSettings,
        base: SessionConfig,
        requested: &SessionConfig,
    ) -> Result<SessionConfig, DriverError> {
        let mut c = base;
        if c.model.is_none() {
            c.model = settings.model.clone();
        }
        if c.effort.is_none() {
            c.effort = settings.effort.clone();
        }
        if c.permission_mode.is_none() {
            c.permission_mode = settings.permission_mode.clone();
        }
        if requested.model.is_some() {
            c.model = requested.model.clone();
        }
        if requested.effort.is_some() {
            c.effort = requested.effort.clone();
        }
        if let Some(m) = &requested.permission_mode {
            c.permission_mode = Some(if questions_only(requested) || check_mode(m).is_ok() {
                m.clone()
            } else {
                PermissionMode::Ask
            });
        }
        let Some(model) = &c.model else {
            return Err(invalid(
                "Choose a model (provider/model) for this prompt. Add providers in Settings → Model Servers.",
            ));
        };
        settings
            .resolve_model(&self.inner.registry, model)
            .map_err(|e| invalid(format!("model `{model}`: {e}")))?;
        if settings.provider.is_some() {
            c.effort = None;
        } else if let Some(e) = &c.effort {
            parse_effort(e).map_err(invalid)?;
        }
        c.permission_mode.get_or_insert(PermissionMode::Ask);
        Ok(c)
    }

    /// The `model` of the agent file defining `agent_id`, if any.
    fn definition_model(&self, agent_id: &str) -> Option<String> {
        self.inner
            .agents
            .iter()
            .find(|a| a.id == agent_id)
            .and_then(|a| a.model.clone())
    }

    async fn prepare(&self, params: &OpenParams) -> Result<Prepared, DriverError> {
        let mut settings = NativeSettings::parse(&params.agent_settings).map_err(invalid)?;
        if questions_only(&params.config) {
            settings.mcp = Some(Vec::new());
            settings.subagents = Some(Vec::new());
        }
        if settings.provider.is_some() {
            settings.subagents = Some(Vec::new());
        }
        if settings.model.is_none() {
            settings.model = self.definition_model(&params.agent_id.0);
        }
        for rules in [
            &settings.permissions,
            &settings.user_permissions,
            &settings.project_permissions,
        ] {
            validate(rules).map_err(invalid)?;
        }
        let root = canonical_root(std::path::Path::new(&params.cwd));
        if !root.is_dir() {
            return Err(invalid(format!("`{}` is not a directory", params.cwd)));
        }
        let servers: Vec<McpServer> = match &settings.mcp {
            None => params.mcp_servers.clone(),
            Some(names) => {
                let mut out = Vec::new();
                for n in names {
                    let s = params
                        .mcp_servers
                        .iter()
                        .find(|s| s.name() == Some(n.as_str()))
                        .ok_or_else(|| {
                            invalid(format!(
                                "MCP server `{n}` is named in the settings but was not passed"
                            ))
                        })?;
                    out.push(s.clone());
                }
                out
            }
        };
        let mut subagents: Vec<AgentDefinition> = self
            .inner
            .agents
            .iter()
            .filter(|a| a.mode.is_subagent())
            .cloned()
            .collect();
        if let Some(names) = &settings.subagents {
            for n in names {
                if !subagents.iter().any(|a| &a.id == n) {
                    return Err(invalid(format!(
                        "`{n}` is not a native subagent definition"
                    )));
                }
            }
            subagents.retain(|a| names.contains(&a.id));
        }
        if settings.limits.subagent_depth == 0 {
            subagents.clear();
        }
        // The log is opened last, so nothing above leaves a file behind,
        // and it stays locked while the session is open.
        let (record, log, config_changed) = match &params.resume {
            Some(token) => {
                let data = TokenData::parse(token).ok_or_else(|| {
                    invalid("this resume token was not issued by the native driver")
                })?;
                let (mut record, log) = self
                    .inner
                    .sessions
                    .open(&data.session, None)
                    .await
                    .map_err(open_error)?;
                if settings.provider.is_some()
                    && let Some(model) = &record.config.model
                {
                    settings
                        .check_model_scope(model)
                        .map_err(|e| invalid(e.to_string()))?;
                }
                let config =
                    self.resolve_config(&settings, record.config.clone(), &params.config)?;
                let changed = (config != record.config).then(|| config.clone());
                record.config = config;
                (record, log, changed)
            }
            None => {
                let config =
                    self.resolve_config(&settings, SessionConfig::default(), &params.config)?;
                let fresh = SessionRecord::new(uuid::Uuid::new_v4().simple().to_string(), config);
                let (record, log) = self
                    .inner
                    .sessions
                    .open(&fresh.id.clone(), Some(fresh))
                    .await
                    .map_err(open_error)?;
                (record, log, None)
            }
        };
        Ok(Prepared {
            settings,
            record,
            log,
            config_changed,
            root,
            servers,
            subagents,
        })
    }
}

#[async_trait]
impl Driver for NativeDriver {
    fn descriptor(&self) -> DriverDescriptor {
        DriverDescriptor {
            kind: DriverKind::from(NATIVE_KIND),
            name: "Nullius".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        crate::models::probe(
            &self.inner,
            NativeSettings::parse(&params.agent_settings),
            self.definition_model(&params.agent_id.0),
        )
        .await
    }

    async fn open(
        &self,
        params: OpenParams,
        _host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        let p = self.prepare(&params).await?;
        let model = p.record.config.model.clone().unwrap_or_default();
        let ids: Vec<String> = self
            .inner
            .models
            .available(&self.inner.registry, p.settings.provider.as_deref(), false)
            .await
            .iter()
            .map(|m| m.id.clone())
            .collect();
        let questions_only = questions_only(&p.record.config);
        let mut caps = if p.settings.provider.is_some() {
            config::scoped_capabilities(&ids, Some(&model), &p.settings)
        } else {
            capabilities(config::options(&ids, &model), !p.subagents.is_empty())
        };
        if questions_only {
            caps.fork = false;
            caps.rewind = ac_protocol::model::Rewind::None;
            caps.permission_modes.clear();
            caps.images = false;
            caps.questions = false;
            caps.plan = false;
            caps.mcp_passthrough = false;
        }
        // The project's own instructions only once a person trusts it
        // (`OpenParams::project_trusted`).
        let agents_md = if !questions_only && params.project_trusted {
            read_agents_md(&p.root).await
        } else {
            None
        };
        let system = if questions_only {
            "Answer questions using only this conversation. You have no tools or access to files or commands.".to_owned()
        } else {
            system_prompt(
                params
                    .system_prompt
                    .as_deref()
                    .or(p.settings.instructions.as_deref()),
                agents_md.as_deref(),
                &p.root,
            )
        };
        let saved = RuleStore::open(&self.inner.state_dir, &p.root);

        // Nothing below fails before `ready` except the channel closing.
        let startup = McpClient::connect_all(&p.servers, &p.root, self.inner.mcp_settings).await;
        let mut tools = ToolRegistry::new();
        if !questions_only {
            for tool in builtin_tools() {
                if p.settings.allows_builtin(&tool.spec().name) {
                    let _ = tools.register(tool);
                }
            }
        }
        let (mcp_tools, list_errors) = startup.client.tools().await;
        let skipped = tools.register_sorted(mcp_tools);
        let mut problems: Vec<String> = startup.errors.iter().map(|e| e.to_string()).collect();
        problems.extend(list_errors.iter().map(|e| e.to_string()));
        problems.extend(
            skipped
                .iter()
                .map(|n| format!("MCP tool `{n}` clashes with another tool and was left out")),
        );

        let emitter = EventEmitter::new(events);
        let token = TokenData::token(&p.record.id);
        let config = p.record.config.clone();
        let core = Arc::new(Core {
            driver: Arc::clone(&self.inner),
            emitter: emitter.clone(),
            nonce: uuid::Uuid::new_v4().simple().to_string()[..8].to_owned(),
            root: p.root,
            settings: p.settings,
            system,
            agents_md,
            questions_only,
            tools,
            mcp: startup.client,
            saved,
            subagents: p.subagents,
            session_rules: Mutex::new(Vec::new()),
            record: Mutex::new(p.record),
            log: tokio::sync::Mutex::new(Some(p.log)),
            pending: Mutex::new(Default::default()),
            steer: Mutex::new(Steer::default()),
            caps: Mutex::new(caps),
        });
        if let Some(config) = p.config_changed {
            core.commit(vec![Entry::Config { config }]).await;
        }
        let ready = ReadyEvent {
            resume_token: Some(token),
            config,
            capabilities: None,
        };
        if emitter.ready(ready).await.is_err() {
            core.mcp.shutdown().await;
            return Err(DriverError::Crashed {
                message: "the session's event channel is closed".into(),
            });
        }
        for p in problems {
            core.notice(None, NoticeLevel::Warning, NoticeCode::Other, p)
                .await;
        }
        let may_name = !questions_only
            && params.resume.is_none()
            && params.title.is_none()
            && core.settings.titles_on();
        Ok(Box::new(NativeSession::new(core, may_name)))
    }
}
