//! A fake MCP server for the tests, served over stdio (by re-running the
//! test binary with `AC_TOOLS_FAKE_MCP` set) or streamable HTTP on
//! 127.0.0.1.
//!
//! Tools:
//! - `echo {text}`: returns the text.
//! - `fail`: returns an error result.
//! - `image`: returns a tiny PNG.
//! - `pid`: returns the server's process id.
//! - `crash`: exits the process (stdio only).
//! - `hang`: never answers.

use std::net::SocketAddr;
use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::json;
use tokio_util::sync::CancellationToken;

pub const ENV: &str = "AC_TOOLS_FAKE_MCP";

#[derive(Clone)]
pub struct FakeServer;

fn schema(v: serde_json::Value) -> Arc<serde_json::Map<String, serde_json::Value>> {
    match v {
        serde_json::Value::Object(m) => Arc::new(m),
        _ => Arc::new(serde_json::Map::new()),
    }
}

fn tools() -> Vec<Tool> {
    let empty = || schema(json!({"type": "object"}));
    let mut echo = Tool::new(
        "echo",
        "Echo the text back",
        schema(json!({
            "type": "object",
            "properties": {"text": {"type": "string"}},
            "required": ["text"]
        })),
    );
    echo.annotations = Some(ToolAnnotations::default().read_only(true));
    vec![
        echo,
        Tool::new("fail", "Always fails", empty()),
        Tool::new("image", "Returns an image", empty()),
        Tool::new("pid", "Returns the process id", empty()),
        Tool::new("crash", "Exits the server", empty()),
        Tool::new("hang", "Never answers", empty()),
    ]
}

impl ServerHandler for FakeServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.unwrap_or_default();
        let result = match request.name.as_ref() {
            "echo" => {
                let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
                CallToolResult::success(vec![ContentBlock::text(format!("echo: {text}"))])
            }
            "fail" => CallToolResult::error(vec![ContentBlock::text("it failed")]),
            "image" => CallToolResult::success(vec![
                ContentBlock::text("here is a picture"),
                ContentBlock::image("iVBORw==", "image/png"),
            ]),
            "pid" => {
                CallToolResult::success(vec![ContentBlock::text(std::process::id().to_string())])
            }
            "crash" => std::process::exit(3),
            "hang" => {
                std::future::pending::<()>().await;
                CallToolResult::success(vec![])
            }
            other => {
                return Err(ErrorData::invalid_params(format!("no tool {other}"), None));
            }
        };
        Ok(result.into())
    }
}

/// Serve the fake over this process's stdio until the client goes away.
pub fn run_stdio() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| panic!("runtime: {e}"));
    rt.block_on(async {
        let Ok(service) = FakeServer.serve(rmcp::transport::stdio()).await else {
            return;
        };
        let _ = service.waiting().await;
    });
}

/// A fake served over streamable HTTP at `http://<addr>/mcp`.
pub struct HttpFake {
    pub addr: SocketAddr,
    ct: CancellationToken,
}

impl HttpFake {
    /// Serve on `addr` (port 0 for any free port).
    pub async fn start(addr: SocketAddr) -> Self {
        let ct = CancellationToken::new();
        let service: StreamableHttpService<FakeServer, LocalSessionManager> =
            StreamableHttpService::new(
                || Ok(FakeServer),
                Default::default(),
                StreamableHttpServerConfig::default()
                    .with_sse_keep_alive(None)
                    .with_cancellation_token(ct.child_token()),
            );
        let router = axum::Router::new().route_service("/mcp", service);
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .unwrap_or_else(|e| panic!("bind {addr}: {e}"));
        let addr = listener.local_addr().unwrap_or(addr);
        let shutdown = ct.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move { shutdown.cancelled_owned().await })
                .await;
        });
        Self { addr, ct }
    }

    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    pub fn stop(&self) {
        self.ct.cancel();
    }
}
