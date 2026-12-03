//! One MCP server: connecting, listing tools, calling them, and reconnecting
//! after the server crashes or hangs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use ac_protocol::driver::McpServer;
use rmcp::RoleClient;
use rmcp::ServiceExt as _;
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation,
    JsonObject, Tool as McpToolDef,
};
use rmcp::service::{Peer, RunningService, ServiceError};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess};
use tokio::io::AsyncBufReadExt as _;
use tokio::sync::Mutex;

use crate::error::McpError;

/// Timeouts for talking to MCP servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpSettings {
    /// Time allowed to start a server and finish the handshake.
    pub connect_timeout: Duration,
    /// Time allowed for listing tools.
    pub list_timeout: Duration,
    /// Time allowed for one tool call. A server that takes longer is
    /// treated as hung: the call fails and the connection is restarted on
    /// the next call.
    pub call_timeout: Duration,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(30),
            list_timeout: Duration::from_secs(30),
            call_timeout: Duration::from_secs(300),
        }
    }
}

/// A live connection, and the server's process id for a stdio server.
struct Live {
    service: RunningService<RoleClient, ClientConfig>,
    pid: Option<u32>,
}

/// A connection to one configured MCP server. Reconnects on the next use
/// after the server exits or a call times out.
pub struct McpConnection {
    name: String,
    config: McpServer,
    cwd: PathBuf,
    settings: McpSettings,
    live: Mutex<Option<Live>>,
}

impl std::fmt::Debug for McpConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpConnection")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl McpConnection {
    /// Connect to a server. `cwd` is the session's working directory, used
    /// for a stdio server without its own `cwd`.
    pub async fn connect(
        config: McpServer,
        cwd: &Path,
        settings: McpSettings,
    ) -> Result<Self, McpError> {
        let name = config.name().unwrap_or_default().to_owned();
        if name.is_empty() {
            return Err(McpError::Config {
                server: name,
                reason: "the server has no name".to_owned(),
            });
        }
        let conn = Self {
            name,
            config,
            cwd: cwd.to_path_buf(),
            settings,
            live: Mutex::new(None),
        };
        let live = conn.open().await?;
        *conn.live.lock().await = Some(live);
        Ok(conn)
    }

    /// The server's configured name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// True while the connection is up (it may still fail on next use).
    pub async fn is_connected(&self) -> bool {
        self.live
            .lock()
            .await
            .as_ref()
            .is_some_and(|l| !l.service.is_closed())
    }

    /// List the server's tools, following pagination.
    pub async fn list_tools(&self) -> Result<Vec<McpToolDef>, McpError> {
        let peer = self.peer().await?;
        match tokio::time::timeout(self.settings.list_timeout, peer.list_all_tools()).await {
            Ok(Ok(tools)) => Ok(tools),
            Ok(Err(e)) => Err(self.service_error(e).await),
            Err(_) => {
                self.drop_connection(true).await;
                Err(McpError::Timeout {
                    server: self.name.clone(),
                    during: "tools/list",
                    timeout: self.settings.list_timeout,
                })
            }
        }
    }

    /// Call one tool. Dropping the future cancels the request on the server.
    pub async fn call_tool(
        &self,
        tool: &str,
        arguments: Option<JsonObject>,
    ) -> Result<CallToolResult, McpError> {
        let peer = self.peer().await?;
        let mut params = CallToolRequestParams::new(tool.to_owned());
        if let Some(args) = arguments {
            params = params.with_arguments(args);
        }
        match tokio::time::timeout(self.settings.call_timeout, peer.call_tool(params)).await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(e)) => Err(self.service_error(e).await),
            Err(_) => {
                // Treat the server as hung: stop it and start afresh next time.
                self.drop_connection(true).await;
                Err(McpError::Timeout {
                    server: self.name.clone(),
                    during: "tools/call",
                    timeout: self.settings.call_timeout,
                })
            }
        }
    }

    /// Close the connection (and stop a stdio server).
    pub async fn shutdown(&self) {
        self.drop_connection(false).await;
    }

    /// A handle for sending requests, reconnecting first if the server went
    /// away.
    async fn peer(&self) -> Result<Peer<RoleClient>, McpError> {
        let mut live = self.live.lock().await;
        if let Some(l) = live.as_ref()
            && !l.service.is_closed()
        {
            return Ok(l.service.peer().clone());
        }
        if let Some(old) = live.take() {
            stop(old, true);
        }
        tracing::info!(server = %self.name, "reconnecting to MCP server");
        let fresh = self.open().await?;
        let peer = fresh.service.peer().clone();
        *live = Some(fresh);
        Ok(peer)
    }

    /// Forget the connection. `hard` kills a stdio server's process group
    /// at once (it is hung or broken); otherwise it gets the SDK's graceful
    /// shutdown (stdin closed, then SIGTERM, then SIGKILL).
    async fn drop_connection(&self, hard: bool) {
        if let Some(old) = self.live.lock().await.take() {
            stop(old, hard);
        }
    }

    /// Map a request error. Anything but an error answer from the server
    /// itself drops the connection, so the next call reconnects.
    async fn service_error(&self, e: ServiceError) -> McpError {
        match e {
            ServiceError::McpError(err) => McpError::Protocol {
                server: self.name.clone(),
                reason: err.message.to_string(),
            },
            ServiceError::TransportClosed | ServiceError::TransportSend(_) => {
                self.drop_connection(true).await;
                McpError::Closed {
                    server: self.name.clone(),
                }
            }
            other => {
                self.drop_connection(true).await;
                McpError::Protocol {
                    server: self.name.clone(),
                    reason: other.to_string(),
                }
            }
        }
    }

    /// Start the transport and run the handshake.
    async fn open(&self) -> Result<Live, McpError> {
        let info = ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("agentcode", env!("CARGO_PKG_VERSION")),
        );
        let mut pid = None;
        let handshake = match &self.config {
            McpServer::Stdio(s) => {
                let transport = self.spawn_stdio(&s.command, &s.env, s.cwd.as_deref())?;
                pid = transport.id();
                tokio::time::timeout(self.settings.connect_timeout, info.serve(transport))
                    .await
                    .map(|r| r.map_err(|e| e.to_string()))
            }
            McpServer::Http(h) => {
                let headers = self.headers(&h.headers)?;
                let config = StreamableHttpClientTransportConfig::with_uri(h.url.clone())
                    .custom_headers(headers);
                let transport = StreamableHttpClientTransport::from_config(config);
                tokio::time::timeout(self.settings.connect_timeout, info.serve(transport))
                    .await
                    .map(|r| r.map_err(|e| e.to_string()))
            }
            McpServer::Sse(_) => {
                return Err(McpError::UnsupportedTransport {
                    server: self.name.clone(),
                    transport: "sse".to_owned(),
                });
            }
            McpServer::Unknown(u) => {
                return Err(McpError::UnsupportedTransport {
                    server: self.name.clone(),
                    transport: u.tag.clone(),
                });
            }
        };
        match handshake {
            Ok(Ok(service)) => Ok(Live { service, pid }),
            Ok(Err(reason)) => Err(McpError::Protocol {
                server: self.name.clone(),
                reason: format!("handshake failed: {reason}"),
            }),
            Err(_) => {
                // The child (if any) was dropped with the handshake future
                // and is killed by its drop guard.
                Err(McpError::Timeout {
                    server: self.name.clone(),
                    during: "the handshake",
                    timeout: self.settings.connect_timeout,
                })
            }
        }
    }

    fn spawn_stdio(
        &self,
        command: &[String],
        env: &std::collections::BTreeMap<String, String>,
        cwd: Option<&str>,
    ) -> Result<TokioChildProcess, McpError> {
        let Some((program, args)) = command.split_first() else {
            return Err(McpError::Config {
                server: self.name.clone(),
                reason: "`command` is empty".to_owned(),
            });
        };
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(args)
            .envs(env)
            .current_dir(cwd.map(PathBuf::from).unwrap_or_else(|| self.cwd.clone()));
        let mut wrap = process_wrap::tokio::CommandWrap::from(cmd);
        // Own process group, so stopping the server stops its children too.
        #[cfg(unix)]
        wrap.wrap(process_wrap::tokio::ProcessGroup::leader());
        wrap.wrap(process_wrap::tokio::KillOnDrop);
        let (transport, stderr) = TokioChildProcess::builder(wrap)
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| McpError::Spawn {
                server: self.name.clone(),
                source,
            })?;
        if let Some(stderr) = stderr {
            let server = self.name.clone();
            tokio::spawn(async move {
                let mut lines = tokio::io::BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(server = %server, "mcp stderr: {line}");
                }
            });
        }
        Ok(transport)
    }

    fn headers(
        &self,
        headers: &std::collections::BTreeMap<String, String>,
    ) -> Result<HashMap<reqwest::header::HeaderName, reqwest::header::HeaderValue>, McpError> {
        let mut out = HashMap::new();
        for (k, v) in headers {
            let name = reqwest::header::HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
                McpError::Config {
                    server: self.name.clone(),
                    reason: format!("bad header name `{k}`: {e}"),
                }
            })?;
            let value =
                reqwest::header::HeaderValue::from_str(v).map_err(|e| McpError::Config {
                    server: self.name.clone(),
                    reason: format!("bad value for header `{k}`: {e}"),
                })?;
            out.insert(name, value);
        }
        Ok(out)
    }
}

/// Stop a connection; see [`McpConnection::drop_connection`].
fn stop(live: Live, hard: bool) {
    #[cfg(unix)]
    if hard && let Some(pid) = live.pid.and_then(|p| i32::try_from(p).ok()) {
        use nix::sys::signal::{Signal, killpg};
        use nix::unistd::Pid;
        // The server leads its own process group (see `spawn_stdio`).
        let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
    }
    #[cfg(not(unix))]
    let _ = hard;
    live.service.cancellation_token().cancel();
}
