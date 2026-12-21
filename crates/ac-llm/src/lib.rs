//! `ac-llm`: model providers (Anthropic, OpenAI and compatible) and the
//! model catalog for the native loop.
//!
//! Owner: C11 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/agents.md` section 8.1.
//!
//! # Shape
//!
//! - [`ModelProvider`] lists models and streams one [`ModelRequest`].
//! - A [`ModelStream`] yields [`StreamEvent`]s and always ends with
//!   [`StreamEvent::Done`], whose [`AssistantTurn::message`] is the assistant
//!   message in exactly the form to append to history. Never edit it:
//!   providers replay reasoning byte-for-byte and reject altered history.
//! - Tool input is parsed when a call ends; malformed JSON becomes a
//!   [`ToolInputProblem`] on that call, not a stream failure.
//! - Errors are typed ([`LlmError`]) with [`LlmError::is_retryable`] and a
//!   [`Backoff`] helper; the caller decides whether to retry.
//! - [`Registry`] resolves `provider/model` ids to configured providers.
//! - [`Catalog`] holds context sizes and list prices for cost estimates.
//!
//! The crate makes network calls only to configured providers, and to a
//! catalog URL only when the caller passes one to [`download_catalog`].
//! Tests use a local mock server only.

pub mod anthropic;
mod canonical;
mod catalog;
mod config;
mod error;
mod events;
mod http;
pub mod openai;
pub mod openai_compatible;
mod provider;
mod registry;
mod secret;
mod sse;
mod types;

pub use catalog::{
    BUNDLED_CATALOG, Catalog, CatalogError, CatalogModel, CostEstimate, LongContext, Prices,
    download_catalog,
};
pub use config::{ModelId, ProviderConfig, ProviderKind, ProviderOptions, ThinkingDisplay};
pub use error::{Backoff, LlmError};
pub use events::{
    AssistantTurn, ModelStream, StopReason, StreamEvent, ToolCall, ToolInputProblem, Usage,
    parse_tool_input,
};
pub use openai_compatible::{CompatibleReport, test_compatible};
pub use provider::ModelProvider;
pub use registry::{Registry, Resolved, build_provider};
pub use secret::{ApiKey, ApiKeySource, SecretError};
pub use types::{
    CacheHint, CacheTtl, ContentBlock, Dialect, Effort, Message, ModelInfo, ModelRequest,
    NativeContent, OpaqueReasoning, Role, ToolDefinition, ToolResultContent,
};
