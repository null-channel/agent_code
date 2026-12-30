//! A loopback broker scoped to one worker. nono checks host policy and
//! resolves credentials. Only the broker may open upstream connections.
mod route;

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use ac_server::sandbox::Network;
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::response::Response;
use base64::Engine as _;
use hyper_util::rt::TokioIo;
use nono::HostFilter;
use subtle::ConstantTimeEq;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;

use crate::error::{CliError, CliResult};
use route::Route;

pub(super) struct Handle {
    pub port: u16,
    pub environment: BTreeMap<String, String>,
}

struct Broker {
    client: reqwest::Client,
    token: String,
    basic: String,
    routes: BTreeMap<String, Route>,
    hosts: HostFilter,
}

fn failed() -> CliError {
    CliError::new(
        "cannot prepare nono proxy. Check the route, credential source and endpoint policy",
    )
}

pub(super) fn start(
    runtime: &Runtime,
    mut network: Network,
    endpoints: &[String],
    mut secrets: ac_server::vault::Secrets,
) -> CliResult<Handle> {
    let mut random = [0; 32];
    getrandom::fill(&mut random).map_err(|_| failed())?;
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random);
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("nono:{token}"));
    let mut routes = BTreeMap::new();
    for service in network.credentials {
        let custom = network.custom_credentials.remove(&service);
        let secret = secrets.remove(&service);
        let route = Route::load(
            &service,
            custom,
            endpoints,
            secret.as_deref().map(String::as_str),
        )?;
        routes.insert(service, route);
    }
    let hosts =
        HostFilter::new_strict(&network.allow_domain).with_denied_hosts(&network.deny_domain);
    let listener = runtime
        .block_on(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|_| failed())?;
    let port = listener.local_addr().map_err(|_| failed())?.port();
    let proxy = format!("http://nono:{token}@127.0.0.1:{port}");
    let mut environment = BTreeMap::from([
        ("NONO_PROXY_TOKEN".into(), token.clone()),
        ("NODE_USE_ENV_PROXY".into(), "1".into()),
    ]);
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        environment.insert(key.into(), proxy.clone());
    }
    for key in ["NO_PROXY", "no_proxy", "NONO_NO_PROXY"] {
        environment.insert(key.into(), "localhost,127.0.0.1,::1".into());
    }
    for (service, route) in &routes {
        let key = format!("{}_BASE_URL", service.to_ascii_uppercase());
        let url = format!("http://127.0.0.1:{port}/{service}");
        if environment.insert(key, url).is_some()
            || environment
                .insert(route.env.clone(), token.clone())
                .is_some()
        {
            return Err(failed());
        }
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|_| failed())?;
    let state = Arc::new(Broker {
        client,
        token,
        basic: format!("Basic {auth}"),
        routes,
        hosts,
    });
    let app = Router::new().fallback(dispatch).with_state(state);
    runtime.spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(Handle { port, environment })
}

fn matches_token(actual: &[u8], expected: &str) -> bool {
    bool::from(actual.ct_eq(expected.as_bytes()))
}

async fn dispatch(
    State(broker): State<Arc<Broker>>,
    mut request: Request,
) -> Result<Response, StatusCode> {
    if request.method() == Method::CONNECT {
        return tunnel(&broker, &mut request).await;
    }
    let (name, _) = request
        .uri()
        .path()
        .strip_prefix('/')
        .and_then(|s| s.split_once('/'))
        .ok_or(StatusCode::NOT_FOUND)?;
    let route = broker.routes.get(name).ok_or(StatusCode::NOT_FOUND)?;
    route.send(&broker.client, &broker.token, request).await
}

async fn tunnel(broker: &Broker, request: &mut Request) -> Result<Response, StatusCode> {
    let auth = request
        .headers()
        .get(header::PROXY_AUTHORIZATION)
        .ok_or(StatusCode::PROXY_AUTHENTICATION_REQUIRED)?;
    if !matches_token(auth.as_bytes(), &broker.basic) {
        return Err(StatusCode::PROXY_AUTHENTICATION_REQUIRED);
    }
    let authority = request.uri().authority().ok_or(StatusCode::BAD_REQUEST)?;
    let host = authority.host();
    // Check before DNS as well as after. Use the approved addresses directly
    // so there is no second lookup between validation and connection.
    if authority.port_u16() != Some(443) || !broker.hosts.check_host(host, &[]).is_allowed() {
        return Err(StatusCode::FORBIDDEN);
    }
    let addresses: Vec<_> = tokio::net::lookup_host((host, 443))
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?
        .collect();
    let ips: Vec<IpAddr> = addresses.iter().map(|a| a.ip()).collect();
    if !broker.hosts.check_host(host, &ips).is_allowed() {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut remote = TcpStream::connect(&addresses[..])
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let upgrade = hyper::upgrade::on(request);
    tokio::spawn(async move {
        if let Ok(stream) = upgrade.await {
            let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(stream), &mut remote).await;
        }
    });
    Ok(Response::new(Body::empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;
    use axum::routing::get;
    use serde_json::json;

    #[test]
    fn only_the_authorized_endpoint_receives_the_backing_value() {
        check_proxy(false);
        check_proxy(true);
    }

    fn check_proxy(vault: bool) {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("service-key");
        std::fs::write(&key, "dummy-key-material").unwrap();
        let rt = Runtime::new().unwrap();
        let listener = rt
            .block_on(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let router = Router::new().route(
            "/api/items/1",
            get(move |headers: HeaderMap| async move {
                tx.send(headers).unwrap();
                "ok"
            }),
        );
        rt.spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let mut network: Network = serde_json::from_value(json!({
            "credentials":["desk"],
            "custom_credentials":{"desk":{
                "credential_key": format!("file://{}",key.display()),
                "upstream": format!("http://{addr}/api")
            }}
        }))
        .unwrap();
        let mut secrets = ac_server::vault::Secrets::new();
        if vault {
            network
                .custom_credentials
                .get_mut("desk")
                .unwrap()
                .credential_key = None;
            secrets.insert("desk".into(), String::from("dummy-key-material").into());
        }
        let handle = start(&rt, network, &["desk:GET:/items/*".to_owned()], secrets).unwrap();
        let token = &handle.environment["NONO_PROXY_TOKEN"];
        assert_eq!(&handle.environment["DESK_API_KEY"], token);
        assert!(
            !handle
                .environment
                .values()
                .any(|v| v.contains("dummy-key-material"))
        );
        let base = &handle.environment["DESK_BASE_URL"];
        rt.block_on(async {
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let url = format!("{base}/items/1");
            let denied = client.get(&url).send().await.unwrap();
            assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
            let denied = client.post(&url).bearer_auth(token).send().await.unwrap();
            assert_eq!(denied.status(), StatusCode::FORBIDDEN);
            let denied = client
                .get(format!("{url}/extra"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(denied.status(), StatusCode::FORBIDDEN);
            let allowed = client.get(url).bearer_auth(token).send().await.unwrap();
            assert_eq!(allowed.text().await.unwrap(), "ok");
        });
        assert_eq!(
            rx.try_recv().unwrap()["authorization"],
            "Bearer dummy-key-material"
        );
        assert!(rx.try_recv().is_err());
    }
}
