//! The default lowering of user content blocks for a harness.
//!
//! The server passes the user's content blocks to the driver unchanged; the
//! driver turns them into what its harness takes. Most harnesses take text
//! plus images, and every driver uses [`lower_input`] (or the per-block
//! renderers, for blocks its harness has no native form for) so they agree:
//!
//! - `text` is kept as is.
//! - `file` becomes a one-line reference the agent can read, never the
//!   file's content: `File: src/main.rs` or `File: src/main.rs (lines
//!   10-20)`.
//! - `selection` becomes a header line and a fenced excerpt:
//!
//!   ````text
//!   Selection from src/main.rs (lines 3-4):
//!   ```
//!   fn main() {
//!   }
//!   ```
//!   ````
//!
//!   The fence is longer than any run of backticks in the text.
//! - `diagnostics` become a short list: `Diagnostics for src/main.rs:`
//!   followed by `- line 3, error: expected `;` (rustc)` per entry.
//! - `image` blocks are kept apart, in order, in [`LoweredInput::images`];
//!   no placeholder is put in the text. An image without data is skipped.
//! - Blocks of a type this version does not know are skipped and their type
//!   recorded in [`LoweredInput::skipped`].
//!
//! The rendered blocks are joined with a blank line between them. Paths are
//! written as given (absolute, or relative to the workspace root).

use ac_protocol::model::{
    ContentBlock, DiagnosticsBlock, FileBlock, ImageBlock, LineRange, SelectionBlock,
};

/// User input lowered to text plus images.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoweredInput {
    /// Every non-image block rendered and joined with blank lines.
    pub text: String,
    /// The images, in input order.
    pub images: Vec<LoweredImage>,
    /// The type tags of blocks that were skipped (unknown types, images
    /// without data).
    pub skipped: Vec<String>,
}

/// One image from the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoweredImage {
    /// The IANA media type, for example `image/png`.
    pub media_type: String,
    /// The image bytes, base64-encoded (standard alphabet, padded).
    pub data: String,
}

/// Lowers user input with the default rendering (see the module
/// documentation).
pub fn lower_input(blocks: &[ContentBlock]) -> LoweredInput {
    let mut out = LoweredInput::default();
    let mut parts: Vec<String> = Vec::new();
    for block in blocks {
        match block {
            ContentBlock::Text(t) => parts.push(t.text.clone()),
            ContentBlock::File(f) => parts.push(render_file(f)),
            ContentBlock::Selection(s) => parts.push(render_selection(s)),
            ContentBlock::Diagnostics(d) => parts.push(render_diagnostics(d)),
            ContentBlock::Image(ImageBlock {
                media_type,
                data: Some(data),
                ..
            }) => out.images.push(LoweredImage {
                media_type: media_type.clone(),
                data: data.clone(),
            }),
            other => out.skipped.push(other.tag().to_owned()),
        }
    }
    out.text = parts.join("\n\n");
    out
}

/// Only the text of [`lower_input`], for harnesses without images.
pub fn lower_text(blocks: &[ContentBlock]) -> String {
    lower_input(blocks).text
}

/// True when the input holds an `image` block (with or without data).
pub fn has_images(blocks: &[ContentBlock]) -> bool {
    blocks.iter().any(|b| matches!(b, ContentBlock::Image(_)))
}

/// Renders a line range: `line 3` or `lines 3-9`.
pub fn render_range(range: &LineRange) -> String {
    if range.start_line == range.end_line {
        format!("line {}", range.start_line)
    } else {
        format!("lines {}-{}", range.start_line, range.end_line)
    }
}

/// Renders a `file` block as a reference: `File: path` or
/// `File: path (lines 10-20)`.
pub fn render_file(f: &FileBlock) -> String {
    match &f.range {
        Some(r) => format!("File: {} ({})", f.path, render_range(r)),
        None => format!("File: {}", f.path),
    }
}

/// Renders a `selection` block as a header line and a fenced excerpt.
pub fn render_selection(s: &SelectionBlock) -> String {
    let fence = fence_for(&s.text);
    let body = s.text.strip_suffix('\n').unwrap_or(&s.text);
    format!(
        "Selection from {} ({}):\n{fence}\n{body}\n{fence}",
        s.path,
        render_range(&s.range)
    )
}

/// Renders a `diagnostics` block as a short list.
pub fn render_diagnostics(d: &DiagnosticsBlock) -> String {
    let mut out = format!("Diagnostics for {}:", d.path);
    if d.entries.is_empty() {
        out.push_str("\n- none");
    }
    for e in &d.entries {
        out.push_str(&format!(
            "\n- line {}, {}: {}",
            e.line,
            e.severity.as_str(),
            e.message
        ));
        if let Some(source) = &e.source {
            out.push_str(&format!(" ({source})"));
        }
    }
    out
}

/// A backtick fence longer than any run of backticks in `text`, at least
/// three long.
fn fence_for(text: &str) -> String {
    let mut longest = 0usize;
    let mut run = 0usize;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat((longest + 1).max(3))
}

#[cfg(test)]
mod tests {
    use ac_protocol::model::{
        ContentBlock, Diagnostic, DiagnosticSeverity, DiagnosticsBlock, FileBlock, ImageBlock,
        LineRange, SelectionBlock,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    fn range(a: u32, b: u32) -> LineRange {
        LineRange {
            start_line: a,
            end_line: b,
        }
    }

    #[test]
    fn lowers_every_block_kind() {
        let blocks = vec![
            ContentBlock::text("Fix this."),
            ContentBlock::File(FileBlock {
                path: "src/lib.rs".into(),
                range: None,
            }),
            ContentBlock::File(FileBlock {
                path: "src/main.rs".into(),
                range: Some(range(10, 20)),
            }),
            ContentBlock::Selection(SelectionBlock {
                path: "a.md".into(),
                range: range(3, 3),
                text: "use ```code```\n".into(),
            }),
            ContentBlock::Image(ImageBlock {
                media_type: "image/png".into(),
                data: Some("AAAA".into()),
                size: None,
            }),
            ContentBlock::Diagnostics(DiagnosticsBlock {
                path: "src/main.rs".into(),
                entries: vec![Diagnostic {
                    line: 3,
                    severity: DiagnosticSeverity::Error,
                    message: "expected `;`".into(),
                    source: Some("rustc".into()),
                }],
            }),
        ];
        let out = lower_input(&blocks);
        assert_eq!(
            out.text,
            "Fix this.\n\nFile: src/lib.rs\n\nFile: src/main.rs (lines 10-20)\n\n\
             Selection from a.md (line 3):\n````\nuse ```code```\n````\n\n\
             Diagnostics for src/main.rs:\n- line 3, error: expected `;` (rustc)"
        );
        assert_eq!(out.images.len(), 1);
        assert_eq!(out.images[0].media_type, "image/png");
        assert!(out.skipped.is_empty());
        assert!(has_images(&blocks));
    }

    #[test]
    fn skips_images_without_data() {
        let out = lower_input(&[ContentBlock::Image(ImageBlock {
            media_type: "image/png".into(),
            data: None,
            size: Some(3),
        })]);
        assert!(out.images.is_empty());
        assert_eq!(out.skipped, vec!["image".to_owned()]);
    }
}
