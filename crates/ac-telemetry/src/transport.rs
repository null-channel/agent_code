//! Sending a report: one HTTPS POST of the JSON body, nothing else.

use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{CONTENT_TYPE, HeaderValue};
use url::Url;

use crate::error::{Error, SendError};

/// Delivers one encoded report to an endpoint.
#[async_trait]
pub trait Transport: Send + Sync + fmt::Debug {
    /// Sends `body` (the report's JSON) to `endpoint`. One attempt; the
    /// caller decides when to try again.
    async fn send(&self, endpoint: &Url, body: Vec<u8>) -> Result<(), SendError>;
}

/// The real transport: reqwest with rustls.
///
/// It sends the JSON body with `Content-Type: application/json` and the
/// headers HTTP itself needs (`Host`, `Content-Length`). reqwest also always
/// adds `Accept: */*`, which it offers no way to remove; it carries no
/// information. No `User-Agent`, no cookies, no redirects are followed.
#[derive(Debug, Clone)]
pub struct HttpTransport {
    client: reqwest::Client,
}

impl HttpTransport {
    /// A transport with `timeout` per send that honours the system proxy
    /// settings.
    pub fn new(timeout: Duration) -> Result<Self, Error> {
        Self::build(timeout, true)
    }

    /// A transport that ignores proxy settings (for tests against a local
    /// server).
    pub fn direct(timeout: Duration) -> Result<Self, Error> {
        Self::build(timeout, false)
    }

    fn build(timeout: Duration, proxy: bool) -> Result<Self, Error> {
        let mut b = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .referer(false);
        if !proxy {
            b = b.no_proxy();
        }
        let client = b.build().map_err(|e| Error::Client(e.to_string()))?;
        Ok(Self { client })
    }
}

#[async_trait]
impl Transport for HttpTransport {
    async fn send(&self, endpoint: &Url, body: Vec<u8>) -> Result<(), SendError> {
        let res = self
            .client
            .post(endpoint.clone())
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .body(body)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    SendError::Timeout
                } else {
                    SendError::Request(e.without_url().to_string())
                }
            })?;
        let status = res.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(SendError::Status(status.as_u16()))
        }
    }
}
