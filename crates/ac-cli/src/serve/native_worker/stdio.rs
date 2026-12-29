//! The worker end of the existing driver protocol. There is exactly one
//! session, and no connection back to the daemon's privileged host services.
use super::{Bootstrap, descriptor, driver, invalid};
use crate::error::{CliError, CliResult};
use ac_driver_api::{Driver, DriverSession, EventSender, NullHost};
use ac_protocol::driver::{
    DRIVER_EVENT_METHOD, DRIVER_PROTOCOL_VERSION, DriverCall, DriverError, DriverEvent,
    DriverEventParams, DriverForkResult, DriverInitializeResult, DriverOpenResult,
    DriverSetConfigResult, ReadyEvent,
};
use ac_protocol::framing::{MAX_MESSAGE_BYTES, decode_line, encode_line};
use ac_protocol::{Message, RpcNotification, RpcResponse};
use serde::Serialize;
use serde_json::{Value, json};
use std::io;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Stdout};
use tokio::sync::mpsc;

pub(crate) fn run() -> CliResult {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| CliError::new(e.to_string()))?;
    let result = runtime.block_on(serve());
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    result.map_err(|e| CliError::new(e.to_string()))
}

async fn send(out: &mut Stdout, value: impl Serialize) -> io::Result<()> {
    let line = encode_line(&value).map_err(io::Error::other)?;
    out.write_all(&line).await?;
    out.flush().await
}

struct Output {
    stdout: Stdout,
    id: String,
    ready: Option<ReadyEvent>,
}

impl Output {
    // Keep a single read or dispatch future alive while events arrive.
    async fn during<T>(
        &mut self,
        rx: &mut mpsc::Receiver<DriverEvent>,
        pending: impl Future<Output = T>,
    ) -> io::Result<T> {
        tokio::pin!(pending);
        loop {
            tokio::select! {
                Some(event) = rx.recv() => self.event(event).await?,
                result = &mut pending => return Ok(result),
            }
        }
    }

    async fn event(&mut self, event: DriverEvent) -> io::Result<()> {
        if let DriverEvent::Ready(ready) = event {
            self.ready = Some(ready);
            return Ok(());
        }
        let params = DriverEventParams {
            session_id: self.id.clone(),
            event,
        };
        send(
            &mut self.stdout,
            RpcNotification::new(DRIVER_EVENT_METHOD, Some(serde_json::to_value(params)?)),
        )
        .await
    }
}

#[derive(Default)]
struct WorkerSession {
    boot: Option<Bootstrap>,
    session: Option<Box<dyn DriverSession>>,
    id: String,
}

impl WorkerSession {
    fn start(&mut self) -> Result<ac_agent::NativeDriver, DriverError> {
        driver(
            self.boot
                .take()
                .ok_or_else(|| invalid("Nullius worker already in use"))?,
        )
    }

    fn get(&mut self, id: &str) -> Result<&mut Box<dyn DriverSession>, DriverError> {
        self.session
            .as_mut()
            .filter(|_| self.id == id)
            .ok_or_else(|| DriverError::NotFound {
                message: "unknown Nullius session".into(),
            })
    }

    async fn dispatch(&mut self, call: DriverCall, tx: EventSender) -> Result<Value, DriverError> {
        use DriverCall::*;
        match call {
            DriverInitialize(p) => {
                if p.protocol != DRIVER_PROTOCOL_VERSION {
                    return Err(invalid("unsupported driver protocol"));
                }
                return Ok(json!(DriverInitializeResult {
                    protocol: DRIVER_PROTOCOL_VERSION,
                    driver: descriptor()
                }));
            }
            DriverProbe(p) => {
                let driver = self.start()?;
                return Ok(json!(driver.probe(&p).await));
            }
            SessionOpen(p) => {
                let driver = self.start()?;
                self.session = Some(driver.open(p.open, Arc::new(NullHost), tx).await?);
                self.id = p.session_id;
            }
            TurnStart(p) => self.get(&p.session_id)?.start_turn(p.input).await?,
            TurnSteer(p) => self.get(&p.session_id)?.steer(p.input).await?,
            TurnInterrupt(p) => self.get(&p.session_id)?.interrupt().await?,
            RequestResolve(p) => {
                self.get(&p.session_id)?
                    .resolve_request(&p.request_id, p.resolution)
                    .await?
            }
            SessionSetConfig(p) => {
                let effect = self.get(&p.session_id)?.set_config(&p.key, p.value).await?;
                return Ok(json!(DriverSetConfigResult { effect }));
            }
            SessionFork(p) => {
                let resume_token = self.get(&p.session_id)?.fork(p.turn_id.as_deref()).await?;
                return Ok(json!(DriverForkResult { resume_token }));
            }
            SessionRewind(p) => self.get(&p.session_id)?.rewind(&p.turn_id).await?,
            SessionClose(p) => {
                self.get(&p.session_id)?;
                self.close().await?;
            }
            DriverShutdown(_) => self.close().await?,
        }
        Ok(json!({}))
    }

    async fn close(&mut self) -> Result<(), DriverError> {
        if let Some(session) = self.session.take() {
            session.close().await?;
        }
        Ok(())
    }

    fn opened(&self, ready: Option<ReadyEvent>) -> Result<Value, DriverError> {
        let (Some(session), Some(ready)) = (&self.session, ready) else {
            return Err(DriverError::Crashed {
                message: "Nullius opened without a ready event".into(),
            });
        };
        Ok(json!(DriverOpenResult {
            capabilities: session.capabilities(),
            resume_token: ready.resume_token,
            config: ready.config
        }))
    }
}

// Keep draining the bounded event channel both between and during calls.
// In particular a turn's start must reach the host before the response.
async fn serve() -> io::Result<()> {
    let mut stdin = BufReader::new(tokio::io::stdin());
    let mut out = Output {
        stdout: tokio::io::stdout(),
        id: String::new(),
        ready: None,
    };
    let mut startup = Vec::new();
    (&mut stdin)
        .take((MAX_MESSAGE_BYTES + 2) as u64)
        .read_until(b'\n', &mut startup)
        .await?;
    let boot = ac_protocol::framing::decode_line_as(&startup).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid Nullius worker configuration",
        )
    })?;
    drop(startup);
    let mut worker = WorkerSession {
        boot: Some(boot),
        ..Default::default()
    };
    let (tx, mut rx) = mpsc::channel(64);
    let mut line = Vec::new();
    loop {
        line.clear();
        let mut input = (&mut stdin).take((MAX_MESSAGE_BYTES + 2) as u64);
        if out
            .during(&mut rx, input.read_until(b'\n', &mut line))
            .await??
            == 0
        {
            return Ok(());
        }
        let Message::Request(request) = decode_line(&line).map_err(io::Error::other)? else {
            continue;
        };
        let call = match DriverCall::parse(&request.method, request.params) {
            Ok(call) => call,
            Err(e) => {
                send(&mut out.stdout, RpcResponse::error(Some(request.id), e)).await?;
                continue;
            }
        };
        let shutdown = matches!(call, DriverCall::DriverShutdown(_));
        let opening = matches!(call, DriverCall::SessionOpen(_));
        if let DriverCall::SessionOpen(p) = &call
            && worker.boot.is_some()
        {
            out.id = p.session_id.clone();
        }
        let mut result = out
            .during(&mut rx, worker.dispatch(call, tx.clone()))
            .await?;
        // Include events sent by the final poll, without letting an active
        // stream starve the response.
        for _ in 0..rx.len() {
            if let Ok(e) = rx.try_recv() {
                out.event(e).await?;
            }
        }
        if opening && result.is_ok() {
            result = worker.opened(out.ready.take());
        }
        let response = match result {
            Ok(value) => RpcResponse::success(request.id, value),
            Err(e) => RpcResponse::error(Some(request.id), e.to_error_object()),
        };
        send(&mut out.stdout, response).await?;
        if shutdown {
            return Ok(());
        }
    }
}
