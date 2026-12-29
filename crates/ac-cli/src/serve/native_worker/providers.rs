//! Reduce provider configuration before it crosses the sandbox boundary.
//! Route URLs and temporary tokens only exist inside the supervised process.
use super::invalid;
use ac_llm::{ApiKeySource, ProviderKind, Registry};
use ac_protocol::driver::DriverError;
use ac_server::local_models::ProviderConfigs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use url::Url;

#[derive(Serialize, Deserialize)]
pub(super) struct Providers {
    configs: ProviderConfigs,
    routes: BTreeMap<String, String>,
}

impl Providers {
    pub fn select(
        all: &ProviderConfigs,
        credentials: Option<&[String]>,
        scope: Option<&str>,
    ) -> Self {
        let mut configs = ProviderConfigs::new();
        let mut routes = BTreeMap::new();
        for (id, original) in all {
            if scope.is_some_and(|s| s != id) {
                continue;
            }
            let mut cfg = original.clone();
            if let Some(allowed) = credentials {
                let route = allowed.iter().find(|name| *name == id).or_else(|| {
                    let vendor = cfg.kind.catalog_vendor()?;
                    allowed
                        .iter()
                        .find(|name| cfg.base_url.is_none() && name.as_str() == vendor)
                });
                if let Some(route) = route {
                    cfg.api_key = None;
                    cfg.headers.clear();
                    cfg.base_url = None;
                    routes.insert(id.clone(), route.clone());
                } else if cfg.api_key.is_some()
                    || !cfg.headers.is_empty()
                    || !cfg.base_url.as_ref().is_some_and(local_endpoint)
                {
                    continue;
                }
            }
            configs.insert(id.clone(), cfg);
        }
        Self { configs, routes }
    }

    pub fn build(mut self) -> Result<Registry, DriverError> {
        for (id, service) in self.routes {
            let key = format!("{}_BASE_URL", service.to_ascii_uppercase());
            let base = std::env::var(key).unwrap_or_default();
            let cfg = self
                .configs
                .get_mut(&id)
                .ok_or_else(|| invalid("missing routed provider"))?;
            cfg.base_url = Some(proxy_url(&base, &service, cfg.kind)?);
            if std::env::var("NONO_PROXY_TOKEN")
                .unwrap_or_default()
                .is_empty()
            {
                return Err(invalid("nono did not supply a proxy token"));
            }
            cfg.api_key = Some(ApiKeySource::Env("NONO_PROXY_TOKEN".into()));
        }
        Ok(ac_server::local_models::registry(
            &self.configs,
            &mut Vec::new(),
        ))
    }
}

fn local_endpoint(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "/" | "/v1" | "/v1/")
}

fn proxy_url(base: &str, service: &str, kind: ProviderKind) -> Result<Url, DriverError> {
    let bad = || invalid("nono did not supply the expected loopback provider route");
    let mut url = Url::parse(base).map_err(|_| bad())?;
    let prefix = format!("/{service}");
    if url.scheme() != "http"
        || !matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
        || url.port().is_none()
        || url.path().trim_end_matches('/') != prefix
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(bad());
    }
    if kind != ProviderKind::Anthropic {
        url.set_path(&format!("{prefix}/v1"));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn removes_secrets_and_ungranted_providers_before_encoding() {
        let configs:ProviderConfigs=serde_json::from_value(json!({
            "chat":{"kind":"openai_compatible","base_url":"https://private.invalid/secret",
                "api_key":{"file":"/secret"},"headers":{"Authorization":"secret"}},
            "cloud":{"kind":"openai","api_key":{"env":"secret"}},
            "other":{"kind":"anthropic","api_key":{"env":"secret"}},
            "anonymous":{"kind":"openai_compatible","base_url":"http://localhost:8080/v1"},
            "local_secret":{"kind":"openai_compatible","base_url":"http://localhost:8080/v1","headers":{"X-Key":"secret"}},
        })).unwrap();
        let services = ["chat".to_owned(), "openai".to_owned()];
        let sandbox = Providers::select(&configs, Some(&services), None);
        assert!(!serde_json::to_string(&sandbox).unwrap().contains("secret"));
        assert_eq!(sandbox.configs.len(), 3);
        assert!(sandbox.configs.contains_key("anonymous"));
        assert_eq!(sandbox.routes["chat"], "chat");
        assert_eq!(sandbox.routes["cloud"], "openai");
        let regular = Providers::select(&configs, None, None);
        assert_eq!(regular.configs, configs);
        assert!(regular.routes.is_empty());
        assert!(
            Providers::select(&configs, Some(&services), Some("other"))
                .configs
                .is_empty()
        );
    }

    #[test]
    fn only_the_supervisors_loopback_route_can_receive_a_proxy_token() {
        for bad in [
            "",
            "http://localhost:8080/chat",
            "http://127.0.0.1:42/other",
            "https://remote.invalid/chat",
            "http://127.0.0.1:43/chat?redirect=1",
            "http://user@127.0.0.1:43/chat",
        ] {
            assert!(proxy_url(bad, "chat", ProviderKind::OpenAi).is_err());
        }
        let good = "http://127.0.0.1:42/chat";
        assert_eq!(
            proxy_url(good, "chat", ProviderKind::OpenAi)
                .unwrap()
                .path(),
            "/chat/v1"
        );
        assert_eq!(
            proxy_url(good, "chat", ProviderKind::Anthropic)
                .unwrap()
                .path(),
            "/chat"
        );
    }
}
