//! A driver wrapping the mock that records the configuration it is opened
//! with and every `set_config` key, to show what the server passes on.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::sync::{Arc, Mutex};

use ac_driver_api::protocol::{
    DriverError, DriverProbeParams, OpenParams, ProbeReport, ResumeToken,
};
use ac_driver_api::{Driver, DriverHost, DriverSession, EventSender, MockDriver};
use ac_protocol::driver::DriverDescriptor;
use ac_protocol::model::{
    Capabilities, ConfigEffect, ConfigValue, ContentBlock, Resolution, SessionConfig,
};
use async_trait::async_trait;

#[derive(Default)]
pub struct Seen {
    /// The configuration of every `open`.
    pub opened: Mutex<Vec<SessionConfig>>,
    /// Every `set_config` key.
    pub keys: Mutex<Vec<String>>,
}

pub struct Recorder {
    inner: MockDriver,
    kind: String,
    pub seen: Arc<Seen>,
}

impl Recorder {
    pub fn new(kind: &str) -> Arc<Self> {
        Arc::new(Self {
            inner: MockDriver::new(),
            kind: kind.to_owned(),
            seen: Arc::new(Seen::default()),
        })
    }
}

#[async_trait]
impl Driver for Recorder {
    fn descriptor(&self) -> DriverDescriptor {
        let mut d = self.inner.descriptor();
        d.kind = self.kind.as_str().into();
        d
    }

    async fn probe(&self, params: &DriverProbeParams) -> ProbeReport {
        self.inner.probe(params).await
    }

    async fn open(
        &self,
        params: OpenParams,
        host: Arc<dyn DriverHost>,
        events: EventSender,
    ) -> Result<Box<dyn DriverSession>, DriverError> {
        self.seen.opened.lock().unwrap().push(params.config.clone());
        let inner = self.inner.open(params, host, events).await?;
        Ok(Box::new(RecSession {
            inner,
            seen: self.seen.clone(),
        }))
    }
}

struct RecSession {
    inner: Box<dyn DriverSession>,
    seen: Arc<Seen>,
}

#[async_trait]
impl DriverSession for RecSession {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.inner.start_turn(input).await
    }

    async fn interrupt(&mut self) -> Result<(), DriverError> {
        self.inner.interrupt().await
    }

    async fn resolve_request(
        &mut self,
        request_id: &str,
        resolution: Resolution,
    ) -> Result<(), DriverError> {
        self.inner.resolve_request(request_id, resolution).await
    }

    async fn set_config(
        &mut self,
        key: &str,
        value: ConfigValue,
    ) -> Result<ConfigEffect, DriverError> {
        self.seen.keys.lock().unwrap().push(key.to_owned());
        self.inner.set_config(key, value).await
    }

    async fn close(self: Box<Self>) -> Result<(), DriverError> {
        self.inner.close().await
    }

    async fn steer(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError> {
        self.inner.steer(input).await
    }

    async fn fork(&mut self, at: Option<&str>) -> Result<ResumeToken, DriverError> {
        self.inner.fork(at).await
    }

    async fn rewind(&mut self, to: &str) -> Result<(), DriverError> {
        self.inner.rewind(to).await
    }
}
