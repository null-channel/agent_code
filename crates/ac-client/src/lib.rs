//! `ac-client`: the Rust client library for the agentcode protocol.
//!
//! Used by the CLI bridge (`agentcode connect --stdio`), the one-shot
//! `agentcode run` and the desktop shell. Governed by `docs/protocol.md`
//! (sections 3, 6, 7 and 8) and `docs/clients.md` section 5.
//!
//! # Pieces
//!
//! - [`Client`]: a connection that survives disconnects. Generic over its
//!   transport through a [`Connector`], so `ac-net` (Unix socket, WebSocket,
//!   stdio over SSH) plugs in from outside; [`memory`] gives an in-memory
//!   pair for tests.
//! - Typed calls on the `ac-protocol` method traits ([`Client::call`]),
//!   correlated by id, with a timeout, cancelled when dropped. Every
//!   mutating call gets an idempotency key and is re-sent with it after a
//!   reconnect.
//! - The handshake: `auth/pair/redeem` first when the client has a pairing
//!   code and no token, then `initialize`.
//! - Events as streams: [`SessionSubscription`] per session,
//!   [`ServerFeed`] for the server feed, [`Notifications`] for everything.
//! - Reconnect with backoff: initialise again, resubscribe every session
//!   with the last `seq` seen (the subscription stream then carries the
//!   replay or snapshot), resubscribe the server feed, retry in-flight calls.
//!   A resubscribe that fails with an error that may pass is retried with
//!   backoff. One that fails with `unavailable` (the session is on another
//!   computer the server relays, and that computer is not connected) waits
//!   for `machine.changed` to say the computer is back, with the longest
//!   backoff delay as a fallback ([`CallError::unavailable_machine`]).
//! - Bounded buffers: a consumer that stops reading never grows memory
//!   without limit; see the buffering notes on each stream type.
//! - [`SessionMirror`]: a reducer giving the complete view of a session.
//! - [`ConnectionStatus`] as a watch or stream for user interfaces.
//!
//! # Example
//!
//! ```no_run
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! use ac_client::{Client, ClientConfig, SubscribeOptions};
//! use ac_protocol::methods::{SessionList, SessionListParams};
//! use ac_protocol::model::{ClientInfo, ClientKind};
//!
//! let info = ClientInfo { name: "demo".into(), version: "0.1.0".into(), kind: ClientKind::Cli };
//! let config = ClientConfig::new(info).with_token("act_...");
//! # let connector = || async { Ok::<_, std::io::Error>(ac_client::memory::pair().0) };
//! let client = Client::connect(config, connector).await?;
//! let sessions = client.call::<SessionList>(SessionListParams::default()).await?;
//! if let Some(s) = sessions.items.first() {
//!     let mut session = client.subscribe_mirrored(s.id.clone(), SubscribeOptions::default()).await?;
//!     while let Some((_update, _applied)) = session.next().await {
//!         println!("{:?}", session.mirror().status());
//!     }
//! }
//! # Ok(()) }
//! ```

mod actor;
mod client;
mod command;
mod config;
mod error;
pub mod memory;
mod mirror;
mod mirrored;
mod queue;
mod status;
mod subscription;
mod transport;

pub use client::{CallOptions, Client, SubscribeOptions};
pub use config::{Backoff, ClientConfig};
pub use error::{BoxError, CallError, ConnectError};
pub use mirror::{Applied, SessionMirror, SyncState};
pub use mirrored::MirroredSession;
pub use status::{ConnectionStatus, Handshake};
pub use subscription::{
    Notifications, Resync, ServerFeed, ServerFeedUpdate, SessionSubscription, SessionUpdate,
};
pub use transport::{BoxTransport, Connector};
