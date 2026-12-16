//! The native driver must refuse tool calls even if a provider makes
//! them without a tool definition, including after a resume.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::model::{ConfigValue, PermissionMode};
use common::*;
use serde_json::json;

#[tokio::test]
async fn questions_never_offers_or_executes_tools() {
    let provider = FakeProvider::queue(vec![
        calls(vec![
            ("a", "read", json!({"path":"AGENTS.md"})),
            ("b", "write", json!({"path":"changed","content":"bad"})),
            ("c", "bash", json!({"command":"echo bad > ran"})),
        ]),
        text("I can only answer questions."),
        text("Still here."),
    ]);
    let bed = Bed::new(provider.clone());
    bed.write("AGENTS.md", "PRIVATE PROJECT INSTRUCTIONS");
    let mut params = bed.params(json!({
        "permission_mode":"full_access",
        "mcp":["not-configured"],
        "subagents":["not-configured"]
    }));
    params.project_trusted = true;
    params.system_prompt = Some("PRIVATE AGENT PROMPT".into());
    params.config.permission_mode = Some(PermissionMode::parse("questions"));
    let mut s = bed.open_with(params.clone()).await;
    assert!(s.caps.permission_modes.is_empty());
    assert!(!s.caps.fork && !s.caps.subagents && !s.caps.mcp_passthrough);
    assert!(
        s.session()
            .set_config("permission_mode", ConfigValue::String("full_access".into()))
            .await
            .is_err()
    );
    s.turn("What does @file mean?").await;
    params.resume = s.token.clone();
    s.finish().await;
    let mut resumed = bed.open_with(params).await;
    resumed.turn("Remember?").await;
    resumed.finish().await;

    let requests = provider.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(last_user_text(&requests[0]), "What does @file mean?");
    for req in &requests {
        assert!(req.tools.is_empty());
        let system = req.system.as_deref().unwrap();
        assert!(!system.contains("PRIVATE") && !system.contains("Working directory"));
    }
    let denied = results(&requests[1]);
    assert_eq!(denied.len(), 3);
    assert!(
        denied
            .iter()
            .all(|(_, out, err)| *err && !out.contains("PRIVATE"))
    );
    assert!(bed.read("changed").is_none() && bed.read("ran").is_none());
}
