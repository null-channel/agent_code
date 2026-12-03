//! The editor's side of the bridge: stdin and stdout as line-framed
//! JSON-RPC, and the messages the bridge itself writes there.

use ac_protocol::bridge::{BRIDGE_STATUS_METHOD, BridgeState, BridgeStatusParams};
use ac_protocol::{
    ErrorCode, ErrorObject, Message, RpcId, RpcNotification, RpcRequest, RpcResponse,
};
use futures::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::sync::mpsc;

/// The error code of a request the bridge answers itself because it is not
/// connected (JSON-RPC's implementation-defined server error range).
pub const NOT_CONNECTED: ErrorCode = ErrorCode(-32000);

/// The editor's two directions.
pub struct Editor {
    /// Messages from the editor, in order. Closed at end of input.
    pub rx: mpsc::Receiver<Message>,
    /// Messages to the editor.
    pub tx: mpsc::UnboundedSender<Message>,
}

/// Starts the reader and writer tasks on this process's stdin and stdout.
pub fn stdio() -> Editor {
    let (_peer, mut reader, mut writer) = ac_net::stdio().split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();
    let (in_tx, in_rx) = mpsc::channel::<Message>(64);
    let errors = out_tx.clone();
    tokio::spawn(async move {
        while let Some(item) = reader.next().await {
            match item {
                Ok(m) => {
                    if in_tx.send(m).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    if let Some(resp) = e.to_error_response() {
                        let _ = errors.send(Message::Response(resp));
                    }
                    if e.is_fatal() {
                        break;
                    }
                }
            }
        }
    });
    tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if writer.send(m).await.is_err() {
                break;
            }
        }
        let _ = writer.close().await;
    });
    Editor {
        rx: in_rx,
        tx: out_tx,
    }
}

impl Editor {
    /// Sends a message to the editor. A gone editor is noticed on input.
    pub fn send(&self, m: Message) {
        let _ = self.tx.send(m);
    }

    /// Sends `bridge/status`.
    pub fn status(
        &self,
        state: BridgeState,
        server: Option<String>,
        message: Option<String>,
        attempt: Option<u32>,
    ) {
        let params = BridgeStatusParams {
            state,
            server,
            message,
            attempt,
        };
        let params = serde_json::to_value(params).ok();
        self.send(Message::Notification(RpcNotification::new(
            BRIDGE_STATUS_METHOD,
            params,
        )));
    }

    /// Answers a request with "not connected".
    pub fn not_connected(&self, id: RpcId, why: &str) {
        self.send(Message::Response(RpcResponse::error(
            Some(id),
            ErrorObject::new(
                NOT_CONNECTED,
                format!("the bridge is not connected to the server ({why}); retry after bridge/status reports connected"),
            ),
        )));
    }
}

/// Adds the bridge's token to an `initialize` request that has none.
pub fn with_token(mut req: RpcRequest, token: Option<&str>) -> RpcRequest {
    let Some(token) = token else { return req };
    let params = req
        .params
        .get_or_insert_with(|| Value::Object(serde_json::Map::new()));
    if let Value::Object(map) = params {
        let has = map.get("token").is_some_and(|t| !t.is_null());
        if !has {
            map.insert("token".to_owned(), Value::String(token.to_owned()));
        }
    }
    req
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn adds_a_token_only_when_missing() {
        let req = RpcRequest::new(RpcId::Number(1), "initialize", Some(json!({"protocol": 1})));
        let out = with_token(req.clone(), Some("act_x"));
        assert_eq!(out.params.unwrap()["token"], "act_x");
        let own = RpcRequest::new(
            RpcId::Number(1),
            "initialize",
            Some(json!({"protocol": 1, "token": "act_mine"})),
        );
        assert_eq!(
            with_token(own, Some("act_x")).params.unwrap()["token"],
            "act_mine"
        );
        assert_eq!(with_token(req.clone(), None), req);
    }
}
