//! `ac-agent`: the native agent loop, agent definitions, permission rules,
//! compaction and subagents, behind the same driver interface as the other
//! drivers.
//!
//! Owner: A2 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/agents.md` sections 5.4, 8, 9 and 10.
//!
//! # Using it
//!
//! ```no_run
//! # fn demo(registry: ac_llm::Registry, agents: Vec<ac_agent::AgentDefinition>) {
//! use ac_agent::{NativeDriver, NativeDriverConfig};
//! let catalog = ac_llm::Catalog::bundled().unwrap_or_else(|e| panic!("{e}"));
//! let driver = NativeDriver::new(NativeDriverConfig::new(
//!     registry,
//!     catalog,
//!     "/home/me/.local/state/agentcode/native".into(),
//!     agents,
//! ));
//! // Register it under kind `native` (`ac_agent::NATIVE_KIND`).
//! # let _ = driver;
//! # }
//! ```
//!
//! Per-session settings arrive in `OpenParams`: `agent_settings` (the shape
//! is documented in [`settings`]), `system_prompt` (replaces the default
//! prompt), `config` (model, effort, permission mode) and `mcp_servers`.
//!
//! # Map
//!
//! - [`driver`]: [`NativeDriver`] (`probe`, `open`), [`NativeDriverConfig`].
//! - [`session`]: [`NativeSession`]: turns, steer, interrupt, requests,
//!   config, fork, rewind, close.
//! - [`settings`]: `agent_settings` and [`AgentDefinition`].
//! - [`rules`]: permission rules, layers and modes.
//! - [`names`]: tool names the model APIs accept, and back.
//! - [`usage`]: per-turn, per-model usage and estimated cost.
//! - internal: the loop (`agent_loop`), streaming into items (`stream`),
//!   tool calls (`calls`), requests (`requests`), subagents (`subagent`),
//!   compaction (`compact`), the session's title (`title`), the system
//!   prompt (`prompt`), persistence
//!   (`store` for the record, `journal` for its append-only log on disk).
//!
//! # Capabilities
//!
//! resume, steer, fork, rewind (`conversation`: the server restores files),
//! images, reasoning summaries, plan, questions, subagents (when the session
//! has subagent definitions to run), per-model usage, per-turn cost (an
//! estimate from the catalog), MCP passthrough, system prompt `replace`, and
//! the permission modes `ask`, `accept_edits`, `plan` and `full_access`
//! (not `auto`). Config options: `model` and `effort`, both applying from
//! the next turn; `permission_mode` applies immediately.

mod agent_loop;
mod calls;
mod compact;
pub mod config;
mod core;
mod cut;
pub mod driver;
mod journal;
mod models;
pub mod names;
mod prompt;
mod requests;
pub mod rules;
pub mod session;
pub mod settings;
mod store;
mod stream;
mod subagent;
mod title;
mod toolset;
pub mod usage;

pub use driver::{NATIVE_KIND, NativeDriver, NativeDriverConfig};
pub use rules::{Effect, Rule, RuleAction};
pub use session::NativeSession;
pub use settings::{AgentDefinition, AgentMode, Limits, NativeSettings};
pub use toolset::{QUESTION, TASK, builtin_tool_names};
