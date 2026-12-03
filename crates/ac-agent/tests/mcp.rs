//! MCP tools from the session's servers, through a fake server on loopback
//! streamable HTTP, with tool-name translation for the model.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use ac_protocol::driver::{McpHttpServer, McpServer};
use ac_protocol::model::{ItemBody, ItemStatus, ToolKind};
use common::*;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::json;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
struct Fake;

fn schema() -> Arc<serde_json::Map<String, serde_json::Value>> {
    match json!({"type": "object", "properties": {"q": {"type": "string"}}, "required": ["q"]}) {
        serde_json::Value::Object(m) => Arc::new(m),
        _ => unreachable!(),
    }
}

impl ServerHandler for Fake {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        // Both names become `kb_look_up` for the model; one gets a suffix.
        Ok(ListToolsResult::with_all_items(vec![
            Tool::new("look.up", "Look up with a dot", schema()),
            Tool::new("look_up", "Look up with an underscore", schema()),
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let q = request
            .arguments
            .unwrap_or_default()
            .get("q")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();
        let text = format!("{} answered {q}", request.name);
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]).into())
    }
}

async fn serve() -> (String, CancellationToken) {
    let ct = CancellationToken::new();
    let service: StreamableHttpService<Fake, LocalSessionManager> = StreamableHttpService::new(
        || Ok(Fake),
        Default::default(),
        StreamableHttpServerConfig::default()
            .with_sse_keep_alive(None)
            .with_cancellation_token(ct.child_token()),
    );
    let router = axum::Router::new().route_service("/mcp", service);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = ct.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move { shutdown.cancelled_owned().await })
            .await;
    });
    (format!("http://{addr}/mcp"), ct)
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_tools_are_offered_under_model_safe_names() {
    let (url, stop) = serve().await;
    let provider = FakeProvider::queue(vec![
        call("m1", "kb_look_up_2", json!({"q": "rust"})),
        call("m2", "kb_look_up", json!({"q": "lua"})),
        text("done"),
    ]);
    let bed = Bed::new(provider.clone());
    let mut params = bed.params(json!({
        "mcp": ["kb"],
        "permissions": [{"action": "mcp", "resource": "kb:look_up", "effect": "allow"}]
    }));
    params.mcp_servers = vec![McpServer::Http(McpHttpServer {
        name: "kb".into(),
        url,
        headers: Default::default(),
    })];
    let mut s = bed.open_with(params).await;
    assert!(s.caps.mcp_passthrough);
    s.start("look things up").await;
    // `kb:look.up` is not allowed by a rule: it asks.
    let req = s.wait_request().await;
    let ac_protocol::model::RequestBody::Permission(p) = &req.body else {
        panic!("not a permission request");
    };
    assert!(
        p.permission.title.contains("kb/look.up"),
        "{}",
        p.permission.title
    );
    s.resolve(
        &req.id,
        ac_protocol::model::Resolution::Option(ac_protocol::model::OptionResolution {
            option_id: "allow_once".into(),
            note: None,
        }),
    )
    .await;
    let events = s.turn_end().await;

    let reqs = provider.requests();
    let names: Vec<&str> = reqs[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(
        names.contains(&"kb_look_up") && names.contains(&"kb_look_up_2"),
        "{names:?}"
    );
    for n in &names {
        assert!(
            n.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "{n}"
        );
    }
    // Calls were routed back to the right tools.
    let r = results(&reqs[1]);
    assert_eq!(r[0].1, "look_up answered rust");
    let r = results(&reqs[2]);
    assert_eq!(r[0].1, "look.up answered lua");
    // Items show the tool's own name.
    let items = tool_items(&s.events);
    let shown: Vec<_> = items
        .iter()
        .map(|i| match &i.body {
            ItemBody::ToolCall(t) => (t.tool.name.clone(), t.tool.kind.clone(), i.status.clone()),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(
        shown,
        [
            (
                "kb/look_up".to_owned(),
                ToolKind::Mcp,
                ItemStatus::Completed
            ),
            (
                "kb/look.up".to_owned(),
                ToolKind::Mcp,
                ItemStatus::Completed
            ),
        ]
    );
    let _ = events;
    s.finish().await;
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn denied_mcp_tools_are_not_offered_and_failed_servers_are_reported() {
    let (url, stop) = serve().await;
    let provider = FakeProvider::queue(vec![text("hi")]);
    let bed = Bed::new(provider.clone());
    let mut params = bed.params(json!({
        "project_permissions": [{"action": "mcp", "resource": "kb:look.up", "effect": "deny"}]
    }));
    params.mcp_servers = vec![
        McpServer::Http(McpHttpServer {
            name: "kb".into(),
            url,
            headers: Default::default(),
        }),
        McpServer::Http(McpHttpServer {
            name: "gone".into(),
            url: "http://127.0.0.1:9/mcp".into(),
            headers: Default::default(),
        }),
    ];
    let mut s = bed.open_with(params).await;
    // The failed server is reported as a warning notice after `ready`.
    s.wait_for(|e| {
        matches!(e, ac_protocol::driver::DriverEvent::ItemCompleted(i)
        if matches!(&i.item.body, ItemBody::Notice(n) if n.text.contains("gone")))
    })
    .await;
    s.turn("hi").await;
    let names: Vec<String> = provider.requests()[0]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert!(names.contains(&"kb_look_up_2".to_owned()), "{names:?}");
    assert!(!names.contains(&"kb_look_up".to_owned()), "{names:?}");
    s.finish().await;
    stop.cancel();
}
