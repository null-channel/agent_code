//! Starting an app-server and asking it the session-independent questions:
//! the handshake, the account and the model catalog. Used by `probe` and
//! `open`.

use ac_protocol::driver::{DriverError, ProbeReport};
use std::time::Duration;

use ac_protocol::model::Billing;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::config::{Settings, config_options, model_infos};
use crate::rpc::{Inbound, Rpc, RpcError};
use crate::session::state::capabilities;
use crate::transport::{LaunchError, Launcher, Pipes};
use crate::wire::client::{
    AccountKind, ClientInfo, GetAccountParams, GetAccountResponse, InitializeCapabilities,
    InitializeParams, InitializeResponse, Model, ModelListParams, ModelListResponse,
};

/// Notifications a session never uses; the app-server need not send them.
const OPT_OUT: &[&str] = &[
    "thread/realtime/outputAudio/delta",
    "thread/realtime/transcript/delta",
    "fuzzyFileSearch/sessionUpdated",
    "command/exec/outputDelta",
    "process/outputDelta",
];

/// The longest a probe takes, start to finish, and the longest any one of
/// its calls waits (or the agent's request timeout, when shorter). A binary
/// that does not answer makes the probe report it instead of hanging.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// The most `model/list` pages read.
const MAX_MODEL_PAGES: usize = 20;

/// A started, initialised app-server.
pub struct Connection {
    /// The connection.
    pub rpc: Rpc,
    /// Everything that is not a response.
    pub inbound: mpsc::UnboundedReceiver<Inbound>,
    /// Dropping this stops the app-server.
    pub guard: Box<dyn Send + Sync>,
    /// The handshake's answer.
    pub init: InitializeResponse,
}

/// How to install Codex, for `not installed` messages.
pub const INSTALL_HINT: &str = "Codex is not installed or not on PATH. Install it (for example `npm install -g @openai/codex`) \
     or set `command` in the agent's settings.";

/// How to sign in, for `not authenticated` messages.
pub const LOGIN_HINT: &str = "Codex is not signed in. Run `codex login` in a terminal.";

/// Starts an app-server and completes the handshake. Calls on the
/// connection wait up to `timeout`.
pub async fn connect(
    launcher: &dyn Launcher,
    settings: &Settings,
    cwd: Option<String>,
    timeout: Duration,
) -> Result<Connection, DriverError> {
    let pipes = launch(launcher, settings, cwd).await.map_err(|e| match e {
        LaunchError::NotFound(_) => DriverError::NotInstalled {
            message: INSTALL_HINT.into(),
        },
        LaunchError::Failed { .. } => DriverError::Crashed {
            message: e.to_string(),
        },
    })?;
    handshake(pipes, timeout).await
}

/// Starts an app-server in `cwd` (the server's working directory when
/// `None`).
async fn launch(
    launcher: &dyn Launcher,
    settings: &Settings,
    cwd: Option<String>,
) -> Result<Pipes, LaunchError> {
    let mut spec = settings.launch.clone();
    spec.cwd = cwd;
    launcher.launch(&spec).await
}

/// `initialize` and `initialized` on a started app-server.
async fn handshake(pipes: Pipes, timeout: Duration) -> Result<Connection, DriverError> {
    let (rpc, inbound) = Rpc::start(pipes.stdin, pipes.stdout, timeout);
    let params = InitializeParams {
        client_info: ClientInfo {
            name: "agentcode".into(),
            title: Some("agentcode".into()),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        capabilities: Some(InitializeCapabilities {
            experimental_api: false,
            opt_out_notification_methods: OPT_OUT.iter().map(|s| (*s).to_owned()).collect(),
        }),
    };
    let init: InitializeResponse = rpc
        .call("initialize", &params)
        .await
        .map_err(|e| handshake_error(&e))?;
    rpc.notify("initialized", &Value::Null);
    Ok(Connection {
        rpc,
        inbound,
        guard: pipes.guard,
        init,
    })
}

fn handshake_error(e: &RpcError) -> DriverError {
    DriverError::Crashed {
        message: format!("the Codex app-server failed to start: {e}"),
    }
}

/// `account/read`; `None` when the call fails.
pub async fn read_account(rpc: &Rpc) -> Option<GetAccountResponse> {
    rpc.call(
        "account/read",
        &GetAccountParams {
            refresh_token: false,
        },
    )
    .await
    .ok()
}

/// Every model, following pages; empty when the call fails.
pub async fn list_models(rpc: &Rpc) -> Vec<Model> {
    let mut out = Vec::new();
    let mut cursor = None;
    for _ in 0..MAX_MODEL_PAGES {
        let page: ModelListResponse =
            match rpc.call("model/list", &ModelListParams { cursor }).await {
                Ok(p) => p,
                Err(_) => break,
            };
        out.extend(page.data);
        match page.next_cursor {
            Some(c) if !c.is_empty() => cursor = Some(c),
            _ => break,
        }
    }
    out
}

/// Billing for an account.
pub fn billing_for(account: &GetAccountResponse) -> Option<Billing> {
    account.kind().map(|k| match k {
        AccountKind::Chatgpt { .. } => Billing::Subscription,
        AccountKind::ApiKey => Billing::Metered,
        AccountKind::Other(_) => Billing::NotKnown,
    })
}

/// Billing for an `account/updated` auth mode.
pub fn billing_for_auth_mode(mode: Option<&str>) -> Option<Billing> {
    Some(match mode? {
        "chatgpt" | "chatgptAuthTokens" => Billing::Subscription,
        "apikey" | "bedrockApiKey" | "bedrockAccessKeys" => Billing::Metered,
        _ => Billing::NotKnown,
    })
}

/// True when the account can run turns.
pub fn is_authenticated(account: &GetAccountResponse) -> bool {
    account.account.is_some() || !account.requires_openai_auth
}

/// The whole probe. Never fails; stops the app-server before returning,
/// and gives up after [`PROBE_TIMEOUT`].
///
/// The app-server starts in `cwd` (the directory the server names for the
/// probe), else in the server's working directory. A program that could
/// not be found or started is not installed; one that started and then
/// failed is failing: installed, with the reason and nothing learned.
pub async fn probe(
    launcher: &dyn Launcher,
    settings: &Settings,
    cwd: Option<String>,
) -> ProbeReport {
    let timeout = settings.request_timeout.min(PROBE_TIMEOUT);
    // Dropping the unfinished probe drops its connection, which stops the
    // app-server.
    let inner = probe_inner(launcher, settings, cwd, timeout);
    match tokio::time::timeout(PROBE_TIMEOUT, inner).await {
        Ok(report) => report,
        Err(_) => ProbeReport {
            installed: true,
            message: Some(format!(
                "Codex did not answer within {} seconds.",
                PROBE_TIMEOUT.as_secs()
            )),
            ..ProbeReport::default()
        },
    }
}

async fn probe_inner(
    launcher: &dyn Launcher,
    settings: &Settings,
    cwd: Option<String>,
    timeout: Duration,
) -> ProbeReport {
    let pipes = match launch(launcher, settings, cwd).await {
        Ok(p) => p,
        Err(e) => {
            let message = match e {
                LaunchError::NotFound(_) => INSTALL_HINT.to_owned(),
                LaunchError::Failed { .. } => e.to_string(),
            };
            return ProbeReport {
                installed: false,
                message: Some(message),
                ..ProbeReport::default()
            };
        }
    };
    let conn = match handshake(pipes, timeout).await {
        Ok(c) => c,
        Err(e) => {
            return ProbeReport {
                installed: true,
                message: Some(e.message().to_owned()),
                ..ProbeReport::default()
            };
        }
    };
    let account = read_account(&conn.rpc).await;
    let models = list_models(&conn.rpc).await;
    drop(conn.guard);
    let authenticated = account.as_ref().map(is_authenticated);
    let message = match authenticated {
        Some(false) => Some(LOGIN_HINT.to_owned()),
        None => Some("Codex did not report its account state.".to_owned()),
        Some(true) => None,
    };
    let default_model = models
        .iter()
        .find(|m| m.is_default)
        .map(|m| m.slug().to_owned());
    ProbeReport {
        installed: true,
        version: conn.init.codex_version(),
        authenticated,
        billing: account.as_ref().and_then(billing_for),
        message,
        models: model_infos(&models),
        config: config_options(&models, default_model.as_deref()),
        capabilities: Some(capabilities(&models, default_model.as_deref())),
    }
}

/// `mcp_servers` for Codex's config, from the servers passed through.
/// Codex runs stdio servers and streamable HTTP ones; an SSE server (or a
/// transport this version does not know) is skipped.
pub fn mcp_config(
    servers: &[ac_protocol::driver::McpServer],
) -> Option<serde_json::Map<String, Value>> {
    use ac_protocol::driver::McpServer;
    let mut map = serde_json::Map::new();
    for s in servers {
        match s {
            McpServer::Stdio(s) => {
                let Some((cmd, args)) = s.command.split_first() else {
                    continue;
                };
                let mut v = json!({"command": cmd, "args": args, "env": s.env});
                if let Some(cwd) = &s.cwd {
                    v["cwd"] = json!(cwd);
                }
                map.insert(s.name.clone(), v);
            }
            McpServer::Http(s) => {
                map.insert(
                    s.name.clone(),
                    json!({"url": s.url, "http_headers": s.headers}),
                );
            }
            _ => {
                tracing::warn!(
                    "codex driver: skipping MCP server {:?}: transport not supported",
                    s.name()
                );
            }
        }
    }
    if map.is_empty() {
        return None;
    }
    let mut config = serde_json::Map::new();
    config.insert("mcp_servers".into(), Value::Object(map));
    Some(config)
}
