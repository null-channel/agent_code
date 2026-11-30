//! The provider trait.

use async_trait::async_trait;

use crate::error::LlmError;
use crate::events::ModelStream;
use crate::types::{ModelInfo, ModelRequest};

/// A model provider. Object-safe; use it as `Arc<dyn ModelProvider>`.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// List the models this provider serves, with limits when it reports
    /// them.
    async fn models(&self) -> Result<Vec<ModelInfo>, LlmError>;

    /// Send one request and stream the response. Errors before the first
    /// byte (bad key, rate limit, invalid request) come back here; errors
    /// after that arrive as items of the stream. Dropping the stream aborts
    /// the request.
    async fn stream(&self, req: ModelRequest) -> Result<ModelStream, LlmError>;
}
