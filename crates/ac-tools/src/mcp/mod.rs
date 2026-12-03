//! The MCP client: connect to configured servers over stdio or streamable
//! HTTP, list their tools, and expose each as a [`crate::Tool`] of kind
//! `mcp` named `server/tool`.
//!
//! Built on the official Rust SDK, `rmcp` (Apache-2.0). The older
//! HTTP-with-SSE transport (`McpServer::Sse`) is not supported; connecting
//! to such a server returns [`McpError::UnsupportedTransport`].
//!
//! A server that crashes or hangs does not take the session down: the call
//! in flight fails with an error result, and the next call starts the server
//! again (stdio) or opens a new session (HTTP).

mod connection;
mod tool;

use std::path::Path;
use std::sync::Arc;

use ac_protocol::driver::McpServer;

pub use connection::{McpConnection, McpSettings};
pub use tool::McpTool;

use crate::error::McpError;
use crate::tool::Tool;

/// Every configured MCP server of a session.
#[derive(Debug, Default)]
pub struct McpClient {
    servers: Vec<Arc<McpConnection>>,
}

/// The outcome of connecting to a list of servers: the servers that came
/// up, and an error for each one that did not.
#[derive(Debug)]
pub struct McpStartup {
    /// The client holding the servers that connected.
    pub client: McpClient,
    /// One error per server that failed to connect.
    pub errors: Vec<McpError>,
}

impl McpClient {
    /// Connect to every server, concurrently. A server that fails is
    /// reported in [`McpStartup::errors`] and left out; the rest work.
    pub async fn connect_all(
        servers: &[McpServer],
        cwd: &Path,
        settings: McpSettings,
    ) -> McpStartup {
        let attempts = servers
            .iter()
            .map(|cfg| McpConnection::connect(cfg.clone(), cwd, settings));
        let results = futures::future::join_all(attempts).await;
        let mut client = McpClient::default();
        let mut errors = Vec::new();
        for r in results {
            match r {
                Ok(conn) => client.servers.push(Arc::new(conn)),
                Err(e) => errors.push(e),
            }
        }
        McpStartup { client, errors }
    }

    /// Add an already connected server.
    pub fn add(&mut self, conn: McpConnection) {
        self.servers.push(Arc::new(conn));
    }

    /// The connected servers.
    pub fn servers(&self) -> &[Arc<McpConnection>] {
        &self.servers
    }

    /// List every server's tools as [`Tool`]s, sorted by name. A server
    /// whose listing fails contributes an error instead.
    pub async fn tools(&self) -> (Vec<Arc<dyn Tool>>, Vec<McpError>) {
        let lists = futures::future::join_all(
            self.servers
                .iter()
                .map(|s| async move { s.list_tools().await.map(|defs| (s.clone(), defs)) }),
        )
        .await;
        let mut tools: Vec<Arc<dyn Tool>> = Vec::new();
        let mut errors = Vec::new();
        for r in lists {
            match r {
                Ok((conn, defs)) => {
                    for def in defs {
                        tools.push(Arc::new(McpTool::new(conn.clone(), def)));
                    }
                }
                Err(e) => errors.push(e),
            }
        }
        tools.sort_by_key(|t| t.spec().name);
        (tools, errors)
    }

    /// Close every connection and stop every stdio server.
    pub async fn shutdown(&self) {
        futures::future::join_all(self.servers.iter().map(|s| s.shutdown())).await;
    }
}
