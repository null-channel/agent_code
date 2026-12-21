//! Provider scoping, model discovery and local fallbacks without network calls.

#![allow(clippy::unwrap_used)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ac_agent::{AgentDefinition, NativeDriver, NativeDriverConfig};
use ac_driver_api::Driver;
use ac_llm::{
    Catalog, LlmError, ModelInfo, ModelProvider, ModelRequest, ModelStream, ProviderKind, Registry,
};
use ac_protocol::driver::{DriverError, DriverEvent, DriverProbeParams, OpenParams};
use ac_protocol::model::{ConfigValue, ContentBlock, ImageBlock};
use async_trait::async_trait;
use serde_json::{Value, json};

use common::{Bed, FakeProvider, S, call, ends_with_results, is_title_request, text};

struct ListingProvider {
    calls: AtomicUsize,
    listing: Mutex<Result<Vec<ModelInfo>, LlmError>>,
    model: Arc<FakeProvider>,
}

impl ListingProvider {
    fn new(listing: Result<Vec<ModelInfo>, LlmError>, model: Arc<FakeProvider>) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            listing: Mutex::new(listing),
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
        let params = self.params(json!({}));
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
