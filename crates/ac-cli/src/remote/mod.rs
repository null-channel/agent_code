//! Reaching a server: resolving the target, starting a local server when
//! needed, opening a transport, and a typed client for commands.

pub mod autostart;
pub mod target;

use std::time::Duration;

use ac_client::{Backoff, BoxError, BoxTransport, Client, ClientConfig, Connector};
use ac_net::{Connection, WsConnectOptions, connect_command, connect_ws, ssh_command};
use ac_protocol::model::{ClientInfo, ClientKind};
use futures::StreamExt;
use futures::future::BoxFuture;

use crate::error::{CliError, CliResult};
use crate::paths::Dirs;
pub use target::Target;

/// Opens one transport to the target.
pub async fn open(target: &Target, dirs: &Dirs) -> CliResult<Connection> {
    match target {
        Target::Local { autostart, .. } => autostart::connect_local(dirs, *autostart).await,
        Target::Ws { url, tls, .. } => {
            let options = WsConnectOptions {
                tls: tls.clone(),
                ..WsConnectOptions::default()
            };
            connect_ws(url, &options)
                .await
                .map_err(|e| CliError::unreachable(format!("cannot reach {url}: {e}")))
        }
        Target::Ssh { host, program, .. } => connect_command(ssh_command(host, program))
            .map_err(|e| CliError::unreachable(format!("cannot run ssh to {host}: {e}"))),
    }
}

/// A transport for `ac-client`: malformed frames are skipped (the client
/// treats an error item as a lost connection), fatal errors end it.
pub fn into_transport(conn: Connection) -> BoxTransport {
    let (_peer, reader, writer) = conn.split();
    let stream = reader.filter_map(|item| async move {
        match item {
            Ok(m) => Some(Ok(m)),
            Err(e) if e.is_fatal() => Some(Err(e)),
            Err(e) => {
                tracing::debug!(error = %e, "skipping a malformed message from the server");
                None
            }
        }
    });
    BoxTransport::from_parts(stream, writer)
}

struct TargetConnector {
    target: Target,
    dirs: Dirs,
}

impl Connector for TargetConnector {
    fn connect(&self) -> BoxFuture<'static, Result<BoxTransport, BoxError>> {
        let target = self.target.clone();
        let dirs = self.dirs.clone();
        Box::pin(async move {
            let conn = open(&target, &dirs)
                .await
                .map_err(|e| -> BoxError { e.message.into() })?;
            Ok(into_transport(conn))
        })
    }
}

/// The client identity the command-line program sends.
pub fn cli_info() -> ClientInfo {
    ClientInfo {
        name: "agentcode-cli".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        kind: ClientKind::Cli,
    }
}

/// Connects a typed client for one command. It does not retry for long:
/// a command fails when the server goes away.
pub async fn client(target: &Target, dirs: &Dirs) -> CliResult<Client> {
    let mut config = ClientConfig::new(cli_info());
    if let Some(t) = target.token() {
        config = config.with_token(t);
    }
    config.connect_timeout = Duration::from_secs(40);
    config.backoff = Backoff {
        initial: Duration::from_millis(200),
        max: Duration::from_secs(2),
        multiplier: 2.0,
        jitter: true,
        max_attempts: Some(3),
    };
    let connector = TargetConnector {
        target: target.clone(),
        dirs: dirs.clone(),
    };
    Client::connect(config, connector)
        .await
        .map_err(|e| match e {
            ac_client::ConnectError::Rejected(o) => CliError::unreachable(format!(
                "{} refused the connection: {}",
                target.describe(),
                crate::error::rpc_text(&o)
            )),
            other => CliError::unreachable(format!("cannot reach {}: {other}", target.describe())),
        })
}
