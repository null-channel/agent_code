//! Header-based nono credential routes. Never accept the upstream, auth
//! header or credential source from a sandbox request.
use ac_server::sandbox::Credential;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::Response;
use url::Url;

use super::{failed, matches_token};
use crate::error::CliResult;

pub(super) struct Route {
    upstream: Url,
    header: HeaderName,
    value: HeaderValue,
    pub env: String,
    endpoints: Vec<(String, String)>,
}

fn builtin(service: &str) -> Option<Credential> {
    let (upstream, header, template, env) = match service {
        "openai" => (
            ac_llm::openai::DEFAULT_BASE_URL.trim_end_matches("/v1"),
            "authorization",
            "Bearer {}",
            "OPENAI_API_KEY",
        ),
        "anthropic" => (
            ac_llm::anthropic::DEFAULT_BASE_URL,
            "x-api-key",
            "{}",
            "ANTHROPIC_API_KEY",
        ),
        _ => return None,
    };
    Some(Credential {
        upstream: upstream.into(),
        inject_header: Some(header.into()),
        credential_format: Some(template.into()),
        env_var: Some(env.into()),
        credential_key: None,
    })
}

impl Route {
    pub fn load(
        service: &str,
        custom: Option<Credential>,
        rules: &[String],
        vault: Option<&str>,
    ) -> CliResult<Self> {
        // Vault-backed built-ins always use the built-in host. A custom
        // route must opt into using the vault without a second key source.
        if vault.is_some()
            && custom
                .as_ref()
                .is_some_and(|c| c.credential_key.is_some() || builtin(service).is_some())
        {
            return Err(failed());
        }
        let def = custom.or_else(|| builtin(service)).ok_or_else(failed)?;
        let upstream = Url::parse(&def.upstream).map_err(|_| failed())?;
        if !(upstream.scheme() == "https"
            || (upstream.scheme() == "http"
                && matches!(upstream.host_str(), Some("127.0.0.1" | "[::1]"))))
            || upstream.host().is_none()
            || upstream.query().is_some()
            || upstream.fragment().is_some()
            || !upstream.username().is_empty()
            || upstream.password().is_some()
        {
            return Err(failed());
        }
        let env = def.env_var.unwrap_or_else(|| {
            format!("{}_API_KEY", service.to_ascii_uppercase().replace('-', "_"))
        });
        nono::validate_destination_env_var(&env).map_err(|_| failed())?;
        if env.starts_with("_AGENTCODE")
            || matches!(env.as_str(), "HOME" | "PATH" | "TMPDIR" | "USER" | "LANG")
        {
            return Err(failed());
        }
        let header: HeaderName = def
            .inject_header
            .as_deref()
            .unwrap_or("authorization")
            .parse()
            .map_err(|_| failed())?;
        if header != header::AUTHORIZATION && !header.as_str().starts_with("x-") {
            return Err(failed());
        }
        let template =
            def.credential_format
                .as_deref()
                .unwrap_or(if header == header::AUTHORIZATION {
                    "Bearer {}"
                } else {
                    "{}"
                });
        if template.matches("{}").count() != 1 {
            return Err(failed());
        }
        let reference = def.credential_key.as_deref().unwrap_or(service);
        if reference.contains("://")
            && !nono::is_file_uri(reference)
            && !nono::is_keyring_uri(reference)
        {
            return Err(failed());
        }
        let stored;
        let secret = if let Some(value) = vault {
            value
        } else {
            stored = nono::load_secret_by_ref("nono", reference, None).map_err(|_| failed())?;
            stored.as_str()
        };
        if secret.is_empty() {
            return Err(failed());
        }
        let mut value =
            HeaderValue::from_str(&template.replace("{}", secret)).map_err(|_| failed())?;
        value.set_sensitive(true);
        let mut endpoints = Vec::new();
        for rule in rules {
            let (name, other) = rule.split_once(':').ok_or_else(failed)?;
            if name == service {
                let (method, path) = other.split_once(':').ok_or_else(failed)?;
                endpoints.push((method.into(), path.into()));
            }
        }
        Ok(Self {
            upstream,
            header,
            value,
            env,
            endpoints,
        })
    }

    pub async fn send(
        &self,
        client: &reqwest::Client,
        token: &str,
        request: Request,
    ) -> Result<Response, StatusCode> {
        let (parts, body) = request.into_parts();
        let authenticated = [&self.header, &header::AUTHORIZATION]
            .into_iter()
            .any(|name| {
                parts.headers.get(name).is_some_and(|auth| {
                    let bytes = auth.as_bytes();
                    let raw = bytes
                        .strip_prefix(b"Bearer ")
                        .or_else(|| bytes.strip_prefix(b"token "))
                        .unwrap_or(bytes);
                    matches_token(raw, token)
                })
            });
        if !authenticated {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let (_, path) = parts.uri.path()[1..]
            .split_once('/')
            .ok_or(StatusCode::BAD_REQUEST)?;
        let path = format!("/{path}");
        if !allowed(&self.endpoints, parts.method.as_str(), &path) {
            return Err(StatusCode::FORBIDDEN);
        }
        let mut url = self.upstream.clone();
        url.set_path(&format!(
            "{}{path}",
            self.upstream.path().trim_end_matches('/')
        ));
        url.set_query(parts.uri.query());
        let mut out = client.request(parts.method, url);
        for key in [
            "content-type",
            "accept",
            "user-agent",
            "anthropic-version",
            "anthropic-beta",
            "openai-beta",
        ] {
            if let Some(value) = parts.headers.get(key) {
                out = out.header(key, value);
            }
        }
        let response = out
            .header(&self.header, &self.value)
            .body(reqwest::Body::wrap_stream(body.into_data_stream()))
            .send()
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        let mut result = Response::builder().status(response.status());
        for name in [
            header::CONTENT_TYPE,
            header::RETRY_AFTER,
            header::CONTENT_ENCODING,
        ] {
            if let Some(value) = response.headers().get(&name) {
                result = result.header(name, value);
            }
        }
        result
            .body(Body::from_stream(response.bytes_stream()))
            .map_err(|_| StatusCode::BAD_GATEWAY)
    }
}

fn allowed(rules: &[(String, String)], method: &str, path: &str) -> bool {
    if path.contains(['%', '\\', ';'])
        || path.contains("//")
        || path.split('/').any(|s| s == "." || s == "..")
    {
        return false;
    }
    rules.is_empty()
        || rules.iter().any(|(verb, pattern)| {
            if verb != "*" && verb != method {
                return false;
            }
            let mut segments = path.split('/');
            let mut expected = pattern.split('/').peekable();
            while let Some(part) = expected.next() {
                if part == "**" {
                    return expected.peek().is_none();
                }
                let Some(actual) = segments.next() else {
                    return false;
                };
                if part != actual && (part != "*" || actual.is_empty()) {
                    return false;
                }
            }
            segments.next().is_none()
        })
}
