//! Content blocks: what a person sends (user content) and what a tool call
//! shows (tool content).
//!
//! Paths: a path in a content block is either absolute or relative to the
//! session's workspace root (`Session.workspace.path`). Line numbers are
//! 1-based and ranges are inclusive.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{open_enum, open_union};

/// An inclusive range of 1-based line numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LineRange {
    /// First line, 1-based.
    pub start_line: u32,
    /// Last line, 1-based, inclusive. Equal to `start_line` for one line.
    pub end_line: u32,
}

open_union! {
    /// A block of content in a user message (`turn/start`, `turn/steer`, the
    /// `user_message` item).
    ///
    /// The server passes the blocks to the driver unchanged and records them
    /// in a `user_message` item. The driver lowers `file`, `selection` and
    /// `diagnostics` blocks into whatever its harness takes (an attachment, a
    /// mention, quoted text).
    #[tag = "type"]
    pub enum ContentBlock {
        /// Plain text typed by the person.
        Text = "text" (TextBlock),
        /// A reference to a file that the agent reads; neither the client nor
        /// the server inlines its content.
        File = "file" (FileBlock),
        /// Text taken from an editor buffer, possibly unsaved.
        Selection = "selection" (SelectionBlock),
        /// An image. Needs the `images` capability.
        Image = "image" (ImageBlock),
        /// Editor diagnostics for one file.
        Diagnostics = "diagnostics" (DiagnosticsBlock),
    }
}

/// Plain text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TextBlock {
    /// The text. May contain newlines.
    pub text: String,
}

/// A reference to a file on the server's machine. The agent reads it (the
/// driver passes it to the harness as a reference); its content is not
/// copied into the message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileBlock {
    /// Absolute, or relative to the session's workspace root.
    pub path: String,
    /// Only these lines. Absent for the whole file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<LineRange>,
}

/// Text from an editor buffer, sent as-is because it may not be saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SelectionBlock {
    /// The buffer's file path: absolute, or relative to the workspace root.
    pub path: String,
    /// Where the text sits in the buffer.
    pub range: LineRange,
    /// The selected text.
    pub text: String,
}

/// An image, inline.
///
/// A client sending an image (`turn/start`, `turn/steer`) must include
/// `data`; the server rejects an image without it as `invalid_params`. When
/// the server sends items (in snapshots, replays, `session/items` pages and
/// events) it may leave `data` out to stay under the message size limit,
/// keeping `size`; the client then fetches the full item with
/// `session/item`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImageBlock {
    /// The IANA media type, for example `image/png`.
    pub media_type: String,
    /// The image bytes, base64-encoded (standard alphabet, padded). Absent
    /// only in server-sent items whose image data was left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    /// Size of the decoded image in bytes. Absent when unknown; the server
    /// sets it when it stores the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

impl ImageBlock {
    /// True when `data` was left out and the full item must be fetched with
    /// `session/item` to show the image.
    pub fn is_elided(&self) -> bool {
        self.data.is_none()
    }
}

/// Diagnostics an editor reports for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiagnosticsBlock {
    /// The file: absolute, or relative to the workspace root.
    pub path: String,
    /// The diagnostics, in editor order.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub entries: Vec<Diagnostic>,
}

/// One diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Diagnostic {
    /// 1-based line.
    pub line: u32,
    /// How serious it is.
    pub severity: DiagnosticSeverity,
    /// The message.
    pub message: String,
    /// What produced it, for example `rust-analyzer`. Absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

open_enum! {
    /// Severity of an editor diagnostic.
    pub enum DiagnosticSeverity {
        /// An error.
        Error = "error",
        /// A warning.
        Warning = "warning",
        /// Information.
        Info = "info",
        /// A hint.
        Hint = "hint",
    }
}

open_union! {
    /// A block of content a tool call shows.
    ///
    /// Every block has `truncated`: true when the server shortened the block
    /// when storing it, keeping the head and the tail. Truncated content
    /// cannot be fetched in full (for a diff, `workspace/diff` gives the real
    /// change).
    #[tag = "type"]
    pub enum ToolContent {
        /// Text, for example a tool's result or error message.
        Text = "text" (ToolText),
        /// A change to one file.
        Diff = "diff" (ToolDiff),
        /// A command and its output.
        Terminal = "terminal" (ToolTerminal),
    }
}

/// Text produced by a tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolText {
    /// The text. May contain newlines.
    pub text: String,
    /// True when the server shortened `text` when storing it, keeping the
    /// head and the tail.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub truncated: bool,
}

/// A change to one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolDiff {
    /// The file: absolute, or relative to the workspace root.
    pub path: String,
    /// The change as a unified diff.
    pub unified: String,
    /// Lines added.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub added: u32,
    /// Lines removed.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub removed: u32,
    /// True when the server shortened `unified` when storing it, keeping the
    /// head and the tail; `workspace/diff` gives the full change.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub truncated: bool,
}

/// A command run by a tool, with its output.
///
/// While the command runs, `item.delta` events on the `output` channel append
/// to `output` of the last `terminal` block of the item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolTerminal {
    /// The command line as shown to the person.
    pub command: String,
    /// The working directory. Absent when it is the workspace root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Combined stdout and stderr so far.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub output: String,
    /// The exit code. Absent while running, or when the process was killed
    /// by a signal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// True when the server shortened `output` when storing it, keeping the
    /// head and the tail.
    #[serde(default, deserialize_with = "crate::util::null_default")]
    pub truncated: bool,
}

impl ContentBlock {
    /// A text block.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(TextBlock { text: text.into() })
    }
}

impl ToolContent {
    /// A text block.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(ToolText {
            text: text.into(),
            truncated: false,
        })
    }
}
