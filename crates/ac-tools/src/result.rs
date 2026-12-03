//! What a tool hands back: content blocks for clients and the text (and
//! images) the model sees.

use ac_protocol::model::{PlanEntry, ToolContent, ToolLocation};

use crate::shorten::shorten;

/// How a tool call ended. Maps onto the `tool_call` item's status:
/// `completed`, `failed`, `cancelled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolOutcome {
    /// The tool did its job.
    Success,
    /// The tool failed, or its input was invalid, or permission was denied.
    /// The model still gets the text and can react.
    Error,
    /// The call was cancelled before it finished.
    Cancelled,
}

/// One part of what the model sees as the tool's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelPart {
    /// Text.
    Text(String),
    /// An image, base64-encoded (standard alphabet, padded).
    Image {
        /// IANA media type, for example `image/png`.
        media_type: String,
        /// The bytes, base64.
        data: String,
    },
}

/// The result of one tool call.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    /// How it ended.
    pub outcome: ToolOutcome,
    /// What clients show (the `tool_call` item's `content`).
    pub content: Vec<ToolContent>,
    /// What goes back to the model as the tool result.
    pub model: Vec<ModelPart>,
    /// Files the call touched (the `tool_call` item's `locations`).
    pub locations: Vec<ToolLocation>,
    /// Set by the `todo` tool: the plan to show as a `plan` item.
    pub plan: Option<Vec<PlanEntry>>,
}

/// Size limits applied to every result by [`crate::ToolRegistry::run`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimits {
    /// Most bytes of text in each content block (`text`, `output`,
    /// `unified`).
    pub content_bytes: usize,
    /// Most bytes in each text part the model sees.
    pub model_bytes: usize,
}

impl Default for OutputLimits {
    fn default() -> Self {
        Self {
            content_bytes: 64 * 1024,
            model_bytes: 32 * 1024,
        }
    }
}

impl ToolResult {
    /// A success whose client content and model text are the same text.
    pub fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            outcome: ToolOutcome::Success,
            content: vec![ToolContent::text(text.clone())],
            model: vec![ModelPart::Text(text)],
            locations: Vec::new(),
            plan: None,
        }
    }

    /// An error the model can read.
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            outcome: ToolOutcome::Error,
            ..Self::text(text)
        }
    }

    /// A cancelled call.
    pub fn cancelled() -> Self {
        Self {
            outcome: ToolOutcome::Cancelled,
            ..Self::text("The tool call was cancelled.")
        }
    }

    /// A success with the given client content and model text.
    pub fn new(content: Vec<ToolContent>, model_text: impl Into<String>) -> Self {
        Self {
            outcome: ToolOutcome::Success,
            content,
            model: vec![ModelPart::Text(model_text.into())],
            locations: Vec::new(),
            plan: None,
        }
    }

    /// Set the outcome.
    pub fn with_outcome(mut self, outcome: ToolOutcome) -> Self {
        self.outcome = outcome;
        self
    }

    /// Add a location.
    pub fn with_location(mut self, path: impl Into<String>, line: Option<u32>) -> Self {
        self.locations.push(ToolLocation {
            path: path.into(),
            line,
        });
        self
    }

    /// True when the outcome is [`ToolOutcome::Error`].
    pub fn is_error(&self) -> bool {
        self.outcome == ToolOutcome::Error
    }

    /// The model's text parts joined with newlines (images left out).
    pub fn model_text(&self) -> String {
        let parts: Vec<&str> = self
            .model
            .iter()
            .filter_map(|p| match p {
                ModelPart::Text(t) => Some(t.as_str()),
                ModelPart::Image { .. } => None,
            })
            .collect();
        parts.join("\n")
    }

    /// Shorten every content block and model text part to the limits,
    /// keeping head and tail and marking content blocks `truncated`.
    pub fn shorten(&mut self, limits: OutputLimits) {
        for block in &mut self.content {
            match block {
                ToolContent::Text(t) => {
                    let s = shorten(&t.text, limits.content_bytes);
                    t.text = s.text;
                    t.truncated |= s.truncated;
                }
                ToolContent::Diff(d) => {
                    let s = shorten(&d.unified, limits.content_bytes);
                    d.unified = s.text;
                    d.truncated |= s.truncated;
                }
                ToolContent::Terminal(term) => {
                    let s = shorten(&term.output, limits.content_bytes);
                    term.output = s.text;
                    term.truncated |= s.truncated;
                }
                ToolContent::Unknown(_) => {}
            }
        }
        for part in &mut self.model {
            if let ModelPart::Text(t) = part
                && t.len() > limits.model_bytes
            {
                *t = shorten(t, limits.model_bytes).text;
            }
        }
    }
}
