//! `ac-protocol`: the wire types of the agentcode protocol.
//!
//! The Rust types here are the contract (protocol.md, architecture.md D2).
//! The JSON Schema in `schema/` and the TypeScript types in
//! `packages/protocol` are generated from them by `just gen`
//! (`ac-protocol-gen`), and `just gen-check` fails when they are stale.
//!
//! Map of the crate:
//!
//! - [`ids`], [`timestamp`]: identifiers and RFC 3339 timestamps.
//! - [`jsonrpc`], [`error`], [`framing`]: the JSON-RPC 2.0 envelope, error
//!   codes and line framing.
//! - [`model`]: sessions, turns, items, requests, usage, agents, projects,
//!   tokens, capabilities.
//! - [`methods`]: params and result of every client method, the method table
//!   and [`methods::ClientCall`] for dispatch.
//! - [`events`]: the `event` notification and every event type.
//! - [`sync`]: `session/subscribe` and `session/items`.
//! - [`driver`]: driver events, open params, probe reports, driver errors and
//!   the stdio driver protocol.
//! - [`bridge`]: the bridge's `bridge/status` notification.
//! - [`codegen`]: JSON Schema and TypeScript generation.
//!
//! # Wire rules
//!
//! Applied everywhere:
//!
//! - `snake_case` names; tagged unions carry `kind` (items, requests), `type`
//!   (content blocks, tool content, events, resolutions), `mode`
//!   (workspaces, subscribe results) or `transport` (MCP servers).
//! - Absent and `null` are equivalent on input, and `None` is omitted on
//!   output. Every non-`Option` field is always written.
//! - An empty JSON array is read as an empty object wherever an object is
//!   expected, for method params as a whole and for fields: Lua encoders
//!   (`vim.json.encode`) cannot tell `{}` from `[]`.
//! - Unknown fields are ignored. Every enum and tagged union inside a message
//!   is open and keeps unknown values (see [`open`]).
//! - No message exceeds [`framing::MAX_MESSAGE_BYTES`]; the server shrinks
//!   what it sends to stay under it (see [`sync`]).
//!
//! # Required and optional fields
//!
//! A property is required in the generated schema and TypeScript when the
//! writer always writes it: every non-`Option` field. Readers still default
//! the fields marked `#[serde(default)]`. In the top-level params of every
//! method (client and driver protocol), defaulted fields are optional, so a
//! caller can send `session/list {}`.
//!
//! **Protocol rule: any field added to an existing type within protocol
//! version 1 must be an `Option`.** `tests/required_fields.rs` enforces it
//! with a snapshot of every type's required set; update the snapshot only
//! when you add a new type.
//!
//! # Turns, input and items
//!
//! - A turn starts only when a client calls `turn/start`; drivers never start
//!   turns by themselves.
//! - The server records a `user_message` item for each `turn/start` and each
//!   `turn/steer`; drivers never emit `user_message` items.
//! - The server passes user content blocks to the driver unchanged. The
//!   driver lowers `file`, `selection` and `diagnostics` blocks into whatever
//!   its harness takes; a `file` block is a reference the agent reads. An
//!   `image` block in client input without `data` is `invalid_params`.
//! - `Item.turn_id` is always set. An item a driver emits while no turn is
//!   running is attached to the most recent turn that has not been rewound
//!   (clients accept `item.started` for a completed turn); if there is none,
//!   the server holds it until the next turn starts. A notice the server creates
//!   between turns, such as `files_reverted`, is recorded when the next turn
//!   starts.
//! - A rewind (`workspace/revert`) keeps the undone turns, marks them with
//!   `rewound_at` and announces them with `turns.rewound`; turn indexes are
//!   never reused.
//! - `item.updated` from the server always carries the complete body; a
//!   driver's `item_updated` may leave delta-fed fields empty (see
//!   [`model::patch`]).

pub mod open;
mod util;

pub mod bridge;
pub mod codegen;
pub mod driver;
pub mod error;
pub mod events;
pub mod framing;
pub mod ids;
pub mod jsonrpc;
pub mod methods;
pub mod model;
pub mod notifications;
pub mod sync;
pub mod timestamp;

pub use error::{ErrorCode, ErrorData, ErrorObject};
pub use events::{Event, EventPayload};
pub use ids::{
    AgentId, DriverKind, IdError, ItemId, MachineId, ProjectId, RequestId, ServerId, SessionId,
    TokenId, TurnId,
};
pub use jsonrpc::{Message, RpcId, RpcNotification, RpcRequest, RpcResponse};
pub use methods::{ClientCall, ClientMethod, Method};
pub use open::UnknownVariant;
pub use timestamp::Timestamp;

/// The client/server protocol version this crate implements.
pub const PROTOCOL_VERSION: u32 = 1;
