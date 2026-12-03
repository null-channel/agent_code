//! `read`: read a text file (optionally a line range) or an image.

use ac_protocol::model::{ToolContent, ToolKind};
use async_trait::async_trait;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};

use super::parse;
use crate::context::{Action, ToolContext};
use crate::paths::resolve_and_permit;
use crate::result::{ModelPart, ToolResult};
use crate::tool::{Tool, ToolSpec};

/// The `read` tool.
#[derive(Debug, Clone)]
pub struct ReadTool {
    /// Largest text file read, in bytes.
    pub max_file_bytes: u64,
    /// Largest image returned, in bytes.
    pub max_image_bytes: u64,
    /// Lines returned when no `limit` is given.
    pub default_lines: u32,
    /// Longer lines are cut to this many characters.
    pub max_line_chars: usize,
}

impl Default for ReadTool {
    fn default() -> Self {
        Self {
            max_file_bytes: 10 * 1024 * 1024,
            max_image_bytes: 5 * 1024 * 1024,
            default_lines: 2000,
            max_line_chars: 2000,
        }
    }
}

#[derive(Deserialize)]
struct Input {
    path: String,
    offset: Option<u32>,
    limit: Option<u32>,
}

/// The image media type for a file name, if it is an image the model takes.
fn image_type(path: &std::path::Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

#[async_trait]
impl Tool for ReadTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read".to_owned(),
            description: format!(
                "Read a file from the workspace. Text comes back with 1-based line numbers; \
                 at most {} lines unless `limit` says otherwise. Use `offset` and `limit` \
                 for a range of a large file. PNG, JPEG, GIF and WebP files come back as \
                 images.",
                self.default_lines
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the workspace root or absolute."},
                    "offset": {"type": "integer", "minimum": 1, "description": "First line to read, 1-based."},
                    "limit": {"type": "integer", "minimum": 1, "description": "Number of lines to read."}
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            kind: ToolKind::Read,
            read_only: true,
        }
    }

    fn title(&self, input: &Value) -> Option<String> {
        input
            .get("path")
            .and_then(Value::as_str)
            .map(|p| format!("Read {p}"))
    }

    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult {
        let input: Input = match parse(input) {
            Ok(i) => i,
            Err(r) => return r,
        };
        let resolved = match resolve_and_permit(cx, Action::Read, &input.path, "Read").await {
            Ok(r) => r,
            Err(r) => return r,
        };
        let meta = match tokio::fs::metadata(&resolved.path).await {
            Ok(m) => m,
            Err(e) => return ToolResult::error(format!("Cannot read {}: {e}", resolved.display)),
        };
        if meta.is_dir() {
            return ToolResult::error(format!(
                "{} is a directory. Use the glob tool to list files.",
                resolved.display
            ));
        }
        if !meta.is_file() {
            return ToolResult::error(format!(
                "{} is not a regular file and was not read.",
                resolved.display
            ));
        }
        if let Some(media_type) = image_type(&resolved.path) {
            return self
                .read_image(&resolved.path, &resolved.display, media_type, meta.len())
                .await;
        }
        if meta.len() > self.max_file_bytes {
            return ToolResult::error(format!(
                "{} is {} bytes, more than the {} byte limit for reading.",
                resolved.display,
                meta.len(),
                self.max_file_bytes
            ));
        }
        let bytes = match tokio::fs::read(&resolved.path).await {
            Ok(b) => b,
            Err(e) => return ToolResult::error(format!("Cannot read {}: {e}", resolved.display)),
        };
        if bytes[..bytes.len().min(8192)].contains(&0) {
            return ToolResult::error(format!(
                "{} looks like a binary file and was not read.",
                resolved.display
            ));
        }
        let text = String::from_utf8_lossy(&bytes);
        self.render(&text, &resolved.display, input.offset, input.limit)
    }
}

impl ReadTool {
    async fn read_image(
        &self,
        path: &std::path::Path,
        display: &str,
        media_type: &str,
        len: u64,
    ) -> ToolResult {
        if len > self.max_image_bytes {
            return ToolResult::error(format!(
                "{display} is {len} bytes, more than the {} byte limit for images.",
                self.max_image_bytes
            ));
        }
        let bytes = match tokio::fs::read(path).await {
            Ok(b) => b,
            Err(e) => return ToolResult::error(format!("Cannot read {display}: {e}")),
        };
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let note = format!("Image {display} ({media_type}, {} bytes)", bytes.len());
        ToolResult {
            model: vec![
                ModelPart::Text(note.clone()),
                ModelPart::Image {
                    media_type: media_type.to_owned(),
                    data,
                },
            ],
            ..ToolResult::new(vec![ToolContent::text(note)], String::new())
        }
        .with_location(display, None)
    }

    fn render(
        &self,
        text: &str,
        display: &str,
        offset: Option<u32>,
        limit: Option<u32>,
    ) -> ToolResult {
        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();
        if total == 0 {
            return ToolResult::text(format!("{display} is empty.")).with_location(display, None);
        }
        let start = offset.unwrap_or(1).max(1) as usize;
        if start > total {
            return ToolResult::error(format!(
                "{display} has {total} lines; offset {start} is past the end."
            ));
        }
        let limit = limit.unwrap_or(self.default_lines).max(1) as usize;
        let end = (start - 1 + limit).min(total);
        let mut out = String::new();
        for (i, line) in lines[start - 1..end].iter().enumerate() {
            let n = start + i;
            if line.chars().count() > self.max_line_chars {
                let cut: String = line.chars().take(self.max_line_chars).collect();
                out.push_str(&format!("{n:>6}\t{cut} [line cut]\n"));
            } else {
                out.push_str(&format!("{n:>6}\t{line}\n"));
            }
        }
        if end < total || start > 1 {
            out.push_str(&format!(
                "(lines {start}-{end} of {total}; use offset and limit to read more)\n"
            ));
        }
        ToolResult::text(out).with_location(display, Some(start as u32))
    }
}
