//! Typed errors. Tool failures are not errors here: they are results the
//! model reads ([`crate::ToolResult::error`]). These are for setting up the
//! registry and connecting to MCP servers.

use std::time::Duration;

/// Registering tools went wrong.
#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    /// Two tools share a name.
    #[error("a tool named `{0}` is already registered")]
    DuplicateName(String),
}

/// Connecting to or talking with an MCP server went wrong.
#[derive(Debug, thiserror::Error)]
pub enum McpError {
    /// The configuration names a transport this client does not speak.
    #[error("MCP server `{server}`: the `{transport}` transport is not supported")]
    UnsupportedTransport {
        /// The server's name.
        server: String,
        /// The transport named in the configuration.
        transport: String,
    },
    /// The configuration is unusable.
    #[error("MCP server `{server}`: invalid configuration: {reason}")]
    Config {
        /// The server's name.
        server: String,
        /// What is wrong.
        reason: String,
    },
    /// The server process could not be started.
    #[error("MCP server `{server}`: cannot start: {source}")]
    Spawn {
        /// The server's name.
        server: String,
        /// The cause.
        #[source]
        source: std::io::Error,
    },
    /// The MCP handshake or a request failed.
    #[error("MCP server `{server}`: {reason}")]
    Protocol {
        /// The server's name.
        server: String,
        /// What happened.
        reason: String,
    },
    /// The server did not answer in time.
    #[error("MCP server `{server}`: no answer to {during} within {timeout:?}")]
    Timeout {
        /// The server's name.
        server: String,
        /// What was being waited for.
        during: &'static str,
        /// How long we waited.
        timeout: Duration,
    },
    /// The connection is closed (the server exited or was shut down).
    #[error("MCP server `{server}`: the connection is closed")]
    Closed {
        /// The server's name.
        server: String,
    },
}
