//! Accepting connections and gluing each `ac-net` connection to a server
//! connection.

use ac_net::{TransportKind, UnixListener, WsListener};
use ac_protocol::Message;
use ac_server::{PeerInfo, Server};
use futures::{SinkExt, StreamExt};
use tokio::sync::{mpsc, watch};

/// What the server is told about a transport's peer. A Unix socket peer
/// with this user's credentials (mode 0600 socket) is trusted and local;
/// everything else must present a token.
pub fn peer_facts(p: &ac_net::PeerInfo) -> PeerInfo {
    let addr = p.remote_addr.map(|a| a.to_string());
    match p.transport {
        TransportKind::Unix | TransportKind::Stdio | TransportKind::Memory if p.trusted_local => {
            PeerInfo {
                trusted_local: true,
                tls: p.tls,
                remote_addr: addr,
            }
        }
        _ => PeerInfo {
            tls: p.tls,
            ..PeerInfo::network(addr)
        },
    }
}

/// Moves messages between one transport connection and the server until
/// either side ends.
pub async fn glue(server: Server, conn: ac_net::Connection) {
    let peer = peer_facts(conn.peer());
    let (stx, mut srx) = server.connect(peer).split();
    let (_peer, mut reader, mut writer) = conn.split();
    // Error answers for malformed input go out on the same writer.
    let (err_tx, mut err_rx) = mpsc::unbounded_channel::<Message>();
    let out = tokio::spawn(async move {
        loop {
            let m = tokio::select! {
                m = srx.recv() => m,
                Some(m) = err_rx.recv() => Some(m),
            };
            let Some(m) = m else { break };
            if writer.send(m).await.is_err() {
                break;
            }
        }
        let _ = writer.close().await;
    });
    while let Some(item) = reader.next().await {
        match item {
            Ok(m) => {
                if stx.send(m).await.is_err() {
                    break;
                }
            }
            Err(e) => {
                if let Some(r) = e.to_error_response() {
                    let _ = err_tx.send(Message::Response(r));
                }
                if e.is_fatal() {
                    tracing::debug!(error = %e, "connection ended");
                    break;
                }
            }
        }
    }
    // Dropping the incoming half lets the server finish what it was given,
    // then the outgoing half ends.
    drop(stx);
    drop(err_tx);
    let _ = out.await;
}

/// Resolves once `stop` is true (or its sender is gone).
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await.map(|_| ());
}

/// Accepts Unix socket connections until `stop` turns true; the listener
/// (and its socket file) is dropped when it returns.
pub async fn unix_loop(listener: UnixListener, server: Server, mut stop: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            r = listener.accept() => match r {
                Ok(conn) => {
                    tokio::spawn(glue(server.clone(), conn));
                }
                Err(e) => {
                    tracing::warn!(error = %e, "accepting a Unix socket connection failed");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            },
            () = stopped(&mut stop) => break,
        }
    }
}

/// Accepts WebSocket connections until `stop` turns true.
pub async fn ws_loop(mut listener: WsListener, server: Server, mut stop: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            c = listener.accept() => match c {
                Some(conn) => {
                    tokio::spawn(glue(server.clone(), conn));
                }
                None => break,
            },
            () = stopped(&mut stop) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_peers_are_trusted_and_websocket_peers_are_not() {
        let mut unix = ac_net::PeerInfo::new(TransportKind::Unix);
        unix.trusted_local = true;
        assert!(peer_facts(&unix).trusted_local);
        let mut ws = ac_net::PeerInfo::new(TransportKind::WebSocket);
        ws.remote_addr = Some("127.0.0.1:1".parse().unwrap());
        ws.trusted_local = true;
        let f = peer_facts(&ws);
        assert!(!f.trusted_local);
        assert_eq!(f.remote_addr.as_deref(), Some("127.0.0.1:1"));
        let other_user = ac_net::PeerInfo::new(TransportKind::Unix);
        assert!(!peer_facts(&other_user).trusted_local);
    }
}
