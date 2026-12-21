//! Model discovery and health reporting for the native driver.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use ac_llm::{LlmError, ModelId, Registry};
use ac_protocol::driver::ProbeReport;
use ac_protocol::model::ModelInfo;
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::config;
use crate::core::DriverInner;
use crate::settings::NativeSettings;

/// Delay between automatic listings during session opens. Probes always refresh.
const SUCCESS_TTL: Duration = Duration::from_secs(60);
const FAILURE_TTL: Duration = Duration::from_secs(5);
const LIST_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) const SCOPED_CONTEXT_WINDOW: u64 = 8_192;
pub(crate) const SCOPED_OUTPUT_TOKENS: u32 = 1_024;

#[derive(Clone)]
pub(crate) struct ModelEntry {
    /// `provider/model`.
    pub id: String,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
}

type ModelList = Result<Vec<ModelEntry>, LlmError>;

struct CachedList {
    at: Instant,
    result: ModelList,
}

pub(crate) struct ModelDiscovery {
    listings: HashMap<String, Mutex<Option<CachedList>>>,
}

impl ModelDiscovery {
    pub fn new(registry: &Registry) -> Self {
        Self {
            listings: registry
                .names()
                .map(|name| (name.to_owned(), Mutex::new(None)))
                .collect(),
        }
    }

    pub async fn list(&self, registry: &Registry, name: &str, refresh: bool) -> ModelList {
        let Some(cache) = self.listings.get(name) else {
            return Err(LlmError::Config(format!(
                "no provider named `{name}` is configured"
            )));
        };
        let Some(provider) = registry.provider(name) else {
            return Err(LlmError::Config(format!(
                "no provider named `{name}` is configured"
            )));
        };
        let mut cached = cache.lock().await;
        if !refresh
            && let Some(entry) = cached.as_ref()
            && entry.at.elapsed()
                < if entry.result.is_ok() {
                    SUCCESS_TTL
                } else {
                    FAILURE_TTL
                }
        {
            return entry.result.clone();
        }
        let result = match tokio::time::timeout(LIST_TIMEOUT, provider.models()).await {
            Ok(result) => result,
            Err(_) => Err(LlmError::Network("listing models timed out".into())),
        };
        let result = result.map(|models| {
            let mut ids = HashSet::new();
            models
                .into_iter()
                .filter(|model| !model.id.trim().is_empty() && ids.insert(model.id.clone()))
                .map(|model| ModelEntry {
                    id: format!("{name}/{}", model.id),
                    context_window: model.context_window,
                    max_output_tokens: model.max_output_tokens,
                })
                .collect()
        });
        if let Err(error) = &result {
            tracing::debug!(provider = %name, "listing models failed: {error}");
        }
        *cached = Some(CachedList {
            at: Instant::now(),
            result: result.clone(),
        });
        result
    }

    pub async fn available(
        &self,
        registry: &Registry,
        provider: Option<&str>,
        refresh: bool,
    ) -> Vec<ModelEntry> {
        if let Some(name) = provider {
            return self.list(registry, name, refresh).await.unwrap_or_default();
        }
        futures::future::join_all(
            registry
                .names()
                .map(|name| self.list(registry, name, refresh)),
        )
        .await
        .into_iter()
        .filter_map(Result::ok)
        .flatten()
        .collect()
    }

    pub async fn limits(&self, model: &str) -> Option<ModelEntry> {
        let id = ModelId::parse(model).ok()?;
        let cache = self.listings.get(&id.provider)?.lock().await;
        let entry = cache.as_ref()?;
        entry
            .result
            .as_ref()
            .ok()?
            .iter()
            .find(|entry| entry.id == model)
            .cloned()
    }
}

pub(crate) async fn probe(
    driver: &DriverInner,
    settings: Result<NativeSettings, String>,
    model_from_definition: Option<String>,
) -> ProbeReport {
    let mut report = ProbeReport {
        installed: true,
        version: Some(env!("CARGO_PKG_VERSION").into()),
        ..ProbeReport::default()
    };
    let settings = match settings {
        Ok(settings) => settings,
        Err(message) => {
            report.message = Some(message);
            return report;
        }
    };
    let model = settings
        .model
        .as_deref()
        .or(model_from_definition.as_deref());
    if let Some(provider) = &settings.provider {
        if let Some(model) = model
            && let Err(error) = settings.resolve_model(&driver.registry, model)
        {
            report.message = Some(error.to_string());
            return report;
        }
        scoped_probe(driver, &settings, provider, model, &mut report).await;
    } else {
        let models = driver.models.available(&driver.registry, None, true).await;
        let ids: Vec<_> = models.iter().map(|m| m.id.clone()).collect();
        report.models = report_models(models, model, false, None);
        if let Some(model) = model {
            match driver.registry.resolve(model) {
                Ok(_) => report.authenticated = Some(true),
                Err(error) => {
                    report.authenticated = Some(false);
                    report.message = Some(format!("model `{model}`: {error}"));
                }
            }
            report.config = config::options(&ids, model);
            let subagents = driver.agents.iter().any(|a| a.mode.is_subagent());
            report.capabilities = Some(config::capabilities(report.config.clone(), subagents));
        } else {
            report.message = Some("no default model: set `model` in the agent settings".into());
        }
    }
    report
}

async fn scoped_probe(
    driver: &DriverInner,
    settings: &NativeSettings,
    provider: &str,
    model: Option<&str>,
    report: &mut ProbeReport,
) {
    let (models, can_configure) = match driver.models.list(&driver.registry, provider, true).await {
        Ok(models) => {
            report.authenticated = Some(true);
            if models.is_empty() {
                report.message = Some(format!(
                    "Provider `{provider}` returned no model IDs. Enter a model ID manually."
                ));
            }
            (models, true)
        }
        Err(error) => {
            use LlmError::{
                Authentication, Config, InvalidRequest, Network, Permission, Protocol, Server,
            };
            let (message, can_configure) = match error {
                Authentication(_) => {
                    report.authenticated = Some(false);
                    ("rejected the credentials.", false)
                }
                Permission(_) => {
                    report.authenticated = Some(false);
                    ("denied access to the model list.", false)
                }
                InvalidRequest(_) | Protocol(_) | Server { status: 501, .. } => {
                    ("could not list models. Enter a model ID manually.", true)
                }
                Network(_) => ("could not be reached.", false),
                Config(_) => ("is not configured.", false),
                _ => ("could not list models. Try again.", false),
            };
            report.message = Some(format!("Provider `{provider}` {message}"));
            (Vec::new(), can_configure)
        }
    };
    let ids: Vec<_> = models.iter().map(|m| m.id.clone()).collect();
    report.models = report_models(models, model, true, settings.limits.context_tokens);
    if can_configure {
        let caps = config::scoped_capabilities(&ids, model);
        report.config = caps.config.clone();
        report.capabilities = Some(caps);
    }
}

fn report_models(
    mut models: Vec<ModelEntry>,
    default: Option<&str>,
    scoped: bool,
    context_override: Option<u64>,
) -> Vec<ModelInfo> {
    if scoped
        && let Some(default) = default
        && !models.iter().any(|entry| entry.id == default)
    {
        models.insert(
            0,
            ModelEntry {
                id: default.to_owned(),
                context_window: None,
                max_output_tokens: None,
            },
        );
    }
    models
        .into_iter()
        .map(|entry| ModelInfo {
            default: default == Some(entry.id.as_str()),
            id: entry.id,
            name: None,
            efforts: if scoped {
                Vec::new()
            } else {
                config::EFFORTS.iter().map(|e| (*e).into()).collect()
            },
            context_size: context_override
                .or(entry.context_window)
                .or(scoped.then_some(SCOPED_CONTEXT_WINDOW)),
        })
        .collect()
}
