//! Opening a connection: the connector, `auth/pair/redeem` when the client
//! has a pairing code and no token, then `initialize`.

use std::sync::Arc;

use ac_protocol::jsonrpc::{Message, RpcId};
use ac_protocol::methods::{
    AuthPairRedeem, AuthPairRedeemParams, AuthTokenCreateResult, Initialize, InitializeParams,
    InitializeResult, Method, request,
};
use futures::{SinkExt, StreamExt};
use tokio::time::timeout;

use crate::config::ClientConfig;
use crate::error::ConnectError;
use crate::status::Handshake;
use crate::transport::{BoxTransport, Connector};

/// A pairing code and the idempotency key used for every attempt to redeem
/// it, so a redeem retried after a lost response returns the same token.
#[derive(Debug, Clone)]
pub(crate) struct Pairing {
    pub(crate) code: String,
    pub(crate) key: String,
}

/// What one connection attempt needs, owned so the attempt can run while
/// the task keeps handling commands.
pub(crate) struct Attempt {
    pub(crate) connector: Arc<dyn Connector>,
    pub(crate) config: Arc<ClientConfig>,
    pub(crate) token: Option<String>,
    pub(crate) pairing: Option<Pairing>,
    pub(crate) connection: u64,
}

/// Opens a transport and handshakes on it.
pub(crate) async fn connect(a: Attempt) -> Result<(BoxTransport, Handshake), ConnectError> {
    let mut transport = timeout(a.config.connect_timeout, a.connector.connect())
        .await
        .map_err(|_| ConnectError::Timeout)?
        .map_err(|e| ConnectError::Transport(e.to_string()))?;
    let hs = timeout(a.config.handshake_timeout, handshake(&mut transport, &a))
        .await
        .map_err(|_| ConnectError::Timeout)??;
    Ok((transport, hs))
}

async fn handshake(t: &mut BoxTransport, a: &Attempt) -> Result<Handshake, ConnectError> {
    let mut token = a.token.clone();
    let mut paired = None;
    if token.is_none()
        && let Some(p) = &a.pairing
    {
        let params = AuthPairRedeemParams {
            code: p.code.clone(),
            client_name: Some(a.config.client.name.clone()),
            idempotency_key: Some(p.key.clone()),
        };
        let r: AuthTokenCreateResult = rpc::<AuthPairRedeem>(t, "pair", &params).await?;
        token = Some(r.secret.clone());
        paired = Some(r);
    }
    let params = InitializeParams {
        protocol: a.config.protocol,
        client: a.config.client.clone(),
        token,
        capabilities: a.config.capabilities.clone(),
    };
    let init: InitializeResult = rpc::<Initialize>(t, "initialize", &params).await?;
    if init.protocol == 0 || init.protocol > a.config.protocol {
        return Err(ConnectError::UnsupportedProtocol(init.protocol));
    }
    Ok(Handshake {
        connection: a.connection,
        initialize: init,
        paired,
    })
}

/// Sends one request and waits for its response, ignoring anything else.
async fn rpc<M: Method>(
    t: &mut BoxTransport,
    id: &str,
    params: &M::Params,
) -> Result<M::Result, ConnectError> {
    let id = RpcId::from(id);
    let req =
        request::<M>(id.clone(), params).map_err(|e| ConnectError::BadResponse(e.to_string()))?;
    t.sink
        .send(Message::Request(req))
        .await
        .map_err(|e| ConnectError::Transport(e.to_string()))?;
    loop {
        match t.stream.next().await {
            Some(Ok(Message::Response(resp))) if resp.id.as_ref() == Some(&id) => {
                let value = resp.outcome.map_err(ConnectError::Rejected)?;
                return serde_json::from_value(value)
                    .map_err(|e| ConnectError::BadResponse(e.to_string()));
            }
            Some(Ok(other)) => {
                tracing::debug!(?other, "ignoring a message during the handshake");
            }
            Some(Err(e)) => return Err(ConnectError::Transport(e.to_string())),
            None => {
                return Err(ConnectError::Transport(
                    "connection closed during the handshake".into(),
                ));
            }
        }
    }
}
