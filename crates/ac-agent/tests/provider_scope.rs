//! Provider scoping, model discovery and local fallbacks without network calls.

#![allow(clippy::unwrap_used)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ac_agent::{AgentDefinition, NativeDriver, NativeDriverConfig, builtin_tool_names};
use ac_driver_api::Driver;
use ac_llm::{
    Catalog, LlmError, ModelInfo, ModelProvider, ModelRequest, ModelStream, ProviderKind, Registry,
};
use ac_protocol::driver::{DriverError, DriverEvent, DriverProbeParams, OpenParams};
use ac_protocol::model::{ConfigValue, ContentBlock, ImageBlock};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::Notify;

use common::{Bed, FakeProvider, S, call, ends_with_results, is_title_request, results, text};

struct ListingProvider {
    calls: AtomicUsize,
    listing: Mutex<Result<Vec<ModelInfo>, LlmError>>,
    pause_listing: Mutex<Option<Arc<Notify>>>,
    model: Arc<FakeProvider>,
}

impl ListingProvider {
    fn new(listing: Result<Vec<ModelInfo>, LlmError>, model: Arc<FakeProvider>) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            listing: Mutex::new(listing),
            pause_listing: Mutex::new(None),
            model,
        })
    }

    fn set_listing(&self, listing: Result<Vec<ModelInfo>, LlmError>) {
        *self.listing.lock().unwrap() = listing;
    }
}

#[async_trait]
impl ModelProvider for ListingProvider {
    async fn models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let pause = self.pause_listing.lock().unwrap().clone();
        if let Some(pause) = pause {
            pause.notified().await;
        }
        self.listing.lock().unwrap().clone()
    }

    async fn stream(&self, req: ModelRequest) -> Result<ModelStream, LlmError> {
        self.model.stream(req).await
    }
}

struct ScopeBed {
    bed: Bed,
    driver: NativeDriver,
    local: Arc<ListingProvider>,
    other: Arc<ListingProvider>,
}

fn model(id: &str) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        display_name: None,
        context_window: None,
        max_output_tokens: None,
    }
}

impl ScopeBed {
    fn new(local_model: Arc<FakeProvider>) -> Self {
        let bed = Bed::new(FakeProvider::queue(Vec::new()));
        let local = ListingProvider::new(Ok(vec![model("listed")]), local_model);
        let other = ListingProvider::new(Ok(vec![model("external")]), bed.provider.clone());
        let mut registry = Registry::new();
        registry.insert(
            "local".into(),
            ProviderKind::OpenAiCompatible,
            local.clone(),
        );
        registry.insert("other".into(), ProviderKind::Anthropic, other.clone());
        let helper: AgentDefinition = serde_json::from_value(json!({
            "id": "external_helper",
            "mode": "subagent",
            "model": "other/external"
        }))
        .unwrap();
        let driver = NativeDriver::new(NativeDriverConfig::new(
            registry,
            Catalog::bundled().unwrap(),
            bed.state.path().to_path_buf(),
            vec![helper],
        ));
        Self {
            bed,
            driver,
            local,
            other,
        }
    }

    fn params(&self, extras: Value) -> OpenParams {
        let mut params = self.bed.params(extras);
        params
            .agent_settings
            .insert("provider".into(), json!("local"));
        params
            .agent_settings
            .insert("model".into(), json!("local/manual"));
        params.config.model = None;
        params
    }

    async fn probe(&self) -> ac_protocol::driver::ProbeReport {
        self.probe_with(json!({})).await
    }

    async fn probe_with(&self, extras: Value) -> ac_protocol::driver::ProbeReport {
        let params = self.params(extras);
        self.driver
            .probe(&DriverProbeParams {
                agent_id: params.agent_id,
                agent_settings: params.agent_settings,
                cwd: Some(params.cwd),
            })
            .await
    }
}

#[tokio::test]
async fn scoped_discovery_refreshes_and_reports_errors_without_listing_other_providers() {
    let bed = ScopeBed::new(FakeProvider::queue(Vec::new()));
    bed.local
        .set_listing(Err(LlmError::Network("connection refused".into())));
    let offline = bed.probe().await;
    assert!(offline.installed);
    assert!(offline.capabilities.is_none());
    assert!(offline.authenticated.is_none());
    assert!(offline.message.unwrap().contains("could not be reached"));

    bed.local
        .set_listing(Err(LlmError::Authentication("bad credentials".into())));
    let unauthorized = bed.probe().await;
    assert_eq!(unauthorized.authenticated, Some(false));
    assert!(unauthorized.capabilities.is_none());
    assert!(unauthorized.message.unwrap().contains("credentials"));

    bed.local
        .set_listing(Err(LlmError::InvalidRequest("HTTP 404".into())));
    let unlisted = bed.probe().await;
    assert!(unlisted.authenticated.is_none());
    assert!(unlisted.capabilities.is_some());
    assert!(unlisted.message.unwrap().contains("manually"));
    assert_eq!(unlisted.models[0].id, "local/manual");

    bed.local
        .set_listing(Ok(vec![model("vendor/listed"), model("vendor/listed")]));
    let online = bed.probe().await;
    let caps = online.capabilities.unwrap();
    assert_eq!(online.authenticated, Some(true));
    assert!(!caps.images && !caps.subagents);
    assert_eq!(caps.config.len(), 1);
    assert_eq!(online.models.len(), 2);
    assert_eq!(online.models[0].id, "local/manual");
    assert!(online.models[0].default);
    assert_eq!(online.models[1].id, "local/vendor/listed");
    assert!(online.models.iter().all(|m| m.efforts.is_empty()));
    assert_eq!(online.models[0].context_size, Some(8_192));
    assert_eq!(bed.local.calls.load(Ordering::Relaxed), 4);
    assert_eq!(bed.other.calls.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn scoped_open_resume_model_selection_and_titles_stay_on_one_provider() {
    let model = FakeProvider::new(|req| {
        if is_title_request(req) {
            text("Local title")
        } else if ends_with_results(req) {
            text("Done")
        } else {
            call(
                "forged_task",
                "task",
                json!({"agent": "external_helper", "prompt": "run"}),
            )
        }
    });
    let bed = ScopeBed::new(model.clone());

    let mut wrong_model = bed.params(json!({}));
    wrong_model.config.model = Some("other/external".into());
    assert!(matches!(
        S::try_open(&bed.driver, wrong_model).await,
        Err(DriverError::InvalidParams { .. })
    ));
    let wrong_title = bed.params(json!({"title_model": "other/external"}));
    assert!(matches!(
        S::try_open(&bed.driver, wrong_title).await,
        Err(DriverError::InvalidParams { .. })
    ));

    let mut external = bed.params(json!({}));
    external.agent_settings.remove("provider");
    external
        .agent_settings
        .insert("model".into(), json!("other/external"));
    let external = S::open(&bed.driver, external).await;
    let mut resume = bed.params(json!({}));
    resume.resume = external.token.clone();
    resume.config.model = Some("local/manual".into());
    external.finish().await;
    assert!(matches!(
        S::try_open(&bed.driver, resume).await,
        Err(DriverError::InvalidParams { .. })
    ));

    // From now on only the scoped provider may list models or stream a request.
    let other_calls = bed.other.calls.load(Ordering::Relaxed);
    let mut params = bed.params(json!({
        "title_model": "local/title",
        "titles": true,
        "instructions": "Follow the workspace style.",
        "effort": "high",
        "limits": {"max_output_tokens": 96, "context_tokens": 4096}
    }));
    params.config.effort = Some("medium".into());
    let mut session = S::open(&bed.driver, params).await;
    assert!(!session.caps.subagents && !session.caps.images);
    assert!(
        session
            .session()
            .set_config("effort", ConfigValue::from("low"))
            .await
            .is_err()
    );
    assert!(
        session
            .session()
            .set_config("model", ConfigValue::from("other/external"))
            .await
            .is_err()
    );
    assert!(
        session
            .session()
            .start_turn(vec![ContentBlock::Image(ImageBlock {
                media_type: "image/png".into(),
                data: Some("AA==".into()),
                size: None,
            })])
            .await
            .is_err()
    );
    session
        .session()
        .set_config("model", ConfigValue::from("local/vendor/manual"))
        .await
        .unwrap();
    session.start("run a task").await;
    // The title is concurrent with the turn. Wait for both events.
    while !session
        .events
        .iter()
        .any(|e| matches!(e, DriverEvent::SessionTitle(_)))
        || !session
            .events
            .iter()
            .any(|e| matches!(e, DriverEvent::TurnCompleted(_)))
    {
        session.next().await;
    }
    session.finish().await;

    let requests = model.requests();
    assert_eq!(requests.len(), 3);
    let title = requests.iter().find(|req| is_title_request(req)).unwrap();
    assert_eq!(title.model, "title");
    for req in requests.iter().filter(|req| !is_title_request(req)) {
        assert_eq!(req.model, "vendor/manual");
        assert_eq!(req.effort, None);
        assert_eq!(req.max_output_tokens, Some(96));
        assert!(
            req.system
                .as_deref()
                .unwrap()
                .contains("Follow the workspace style.")
        );
        assert!(req.tools.iter().all(|tool| tool.name != "task"));
    }
    assert_eq!(title.max_output_tokens, Some(96));
    assert_eq!(bed.other.calls.load(Ordering::Relaxed), other_calls);
    assert!(bed.other.model.requests().is_empty());
}

#[tokio::test]
async fn a_manual_scoped_model_can_stream_without_discovery() {
    let model = FakeProvider::queue(vec![text("Works")]);
    let bed = ScopeBed::new(model.clone());
    bed.local
        .set_listing(Err(LlmError::InvalidRequest("HTTP 404".into())));
    let mut session = S::open(&bed.driver, bed.params(json!({}))).await;
    session.turn("hello").await;
    session.finish().await;
    let requests = model.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].model, "manual");
    assert_eq!(requests[0].max_output_tokens, Some(1_024));
    assert_eq!(bed.local.calls.load(Ordering::Relaxed), 1);
    assert_eq!(bed.other.calls.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn scoped_tool_allowlists_remove_tools_and_reject_calls_to_them() {
    let model = FakeProvider::queue(vec![
        call(
            "forged_write",
            "write",
            json!({"path": "disabled.txt", "content": "do not write"}),
        ),
        text("Done"),
        text("Done"),
    ]);
    let bed = ScopeBed::new(model.clone());
    let available = builtin_tool_names();
    assert!(available.iter().any(|tool| tool == "read"));
    assert!(available.iter().any(|tool| tool == "question"));
    assert!(!available.iter().any(|tool| tool == "task"));

    let settings = json!({"tools": ["read"], "permission_mode": "full_access"});
    let report = bed.probe_with(settings.clone()).await;
    let caps = report.capabilities.unwrap();
    assert!(!caps.questions && !caps.plan);
    let mut session = S::open(&bed.driver, bed.params(settings)).await;
    assert!(!session.caps.questions && !session.caps.plan);
    session.turn("Try to write").await;
    session.finish().await;
    assert!(bed.bed.read("disabled.txt").is_none());

    let requests = model.requests();
    assert_eq!(requests[0].tools.len(), 1);
    assert_eq!(requests[0].tools[0].name, "read");
    let rejected = results(&requests[1]);
    assert!(rejected[0].2 && rejected[0].1.contains("no tool named `write`"));

    let mut session = S::open(&bed.driver, bed.params(json!({"tools": []}))).await;
    session.turn("No built-in tools").await;
    session.finish().await;
    assert!(model.requests()[2].tools.is_empty());
}

#[tokio::test]
async fn concurrent_discovery_shares_a_fetch_and_does_not_delay_a_turn() {
    let provider = FakeProvider::queue(vec![text("No wait")]);
    let bed = ScopeBed::new(provider.clone());
    let mut manual = model("manual");
    manual.max_output_tokens = Some(300);
    bed.local.set_listing(Ok(vec![manual]));
    let mut session = S::open(&bed.driver, bed.params(json!({}))).await;
    let release = Arc::new(Notify::new());
    *bed.local.pause_listing.lock().unwrap() = Some(release.clone());

    let mut first = std::pin::pin!(bed.probe());
    let mut second = std::pin::pin!(bed.probe());
    assert!(futures::poll!(&mut first).is_pending());
    assert!(futures::poll!(&mut second).is_pending());
    assert_eq!(bed.local.calls.load(Ordering::Relaxed), 2);

    tokio::time::timeout(
        Duration::from_secs(2),
        session.turn("Use cached model limits"),
    )
    .await
    .unwrap();
    assert_eq!(provider.requests()[0].max_output_tokens, Some(300));

    release.notify_one();
    let (first, second) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(first, second)
    })
    .await
    .unwrap();
    assert_eq!(first, second);
    assert_eq!(bed.local.calls.load(Ordering::Relaxed), 2);
    session.finish().await;
}

#[tokio::test]
async fn prompt_picker_combines_cloud_and_local_providers_and_isolates_listing_failures() {
    let bed = Bed::new(FakeProvider::queue(vec![]));
    let provider = |ids: &[&str]| {
        ListingProvider::new(
            Ok(ids.iter().map(|id| model(id)).collect()),
            FakeProvider::queue(vec![]),
        )
    };
    let mut registry = Registry::new();
    let responses = provider(&[
        "gpt-text",
        "gpt-text-codex",
        "codex-mini",
        "gpt-image-1",
        "gpt-audio",
        "text-embedding-small",
        "gpt-text",
    ]);
    let messages = provider(&["claude-example"]);
    let local = provider(&["team/chat"]);
    registry.insert("work".into(), ProviderKind::OpenAi, responses.clone());
    registry.insert("personal".into(), ProviderKind::Anthropic, messages.clone());
    registry.insert("desk".into(), ProviderKind::OpenAiCompatible, local.clone());
    let broken = provider(&[]);
    broken.set_listing(Err(LlmError::Authentication("redact-this".into())));
    registry.insert("expired".into(), ProviderKind::OpenAi, broken);
    let driver = NativeDriver::new(NativeDriverConfig::new(
        registry,
        Catalog::bundled().unwrap(),
        bed.state.path().to_owned(),
        vec![],
    ));
    let mut params = bed.params(json!({"titles":false}));
    let report = driver
        .probe(&DriverProbeParams {
            agent_id: params.agent_id.clone(),
            agent_settings: params.agent_settings.clone(),
            cwd: None,
        })
        .await;
    let message = report.message.unwrap();
    assert!(message.contains("expired") && !message.contains("redact-this"));
    assert_eq!(
        report
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        [
            "desk/team/chat",
            "personal/claude-example",
            "work/gpt-text",
            "work/gpt-text-codex",
            "work/codex-mini"
        ]
    );
    assert!(report.models.iter().all(|m| !m.default));
    assert!(report.config[0].default.is_none());
    params.config.model = Some("work/gpt-text-codex".into());
    let mut s = S::open(&driver, params).await;
    s.turn("one").await;
    assert_eq!(responses.model.requests()[0].model, "gpt-text-codex");
    assert!(messages.model.requests().is_empty() && local.model.requests().is_empty());
    s.session()
        .set_config("model", "personal/claude-example".into())
        .await
        .unwrap();
    s.turn("two").await;
    assert_eq!(messages.model.requests()[0].model, "claude-example");
    assert_eq!(responses.model.requests().len(), 1);
    assert!(local.model.requests().is_empty());
    s.finish().await;
}
