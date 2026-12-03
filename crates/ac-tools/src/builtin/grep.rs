//! `grep`: search file contents with a regular expression, respecting ignore
//! files.

use std::path::Path;

use ac_protocol::model::ToolKind;
use async_trait::async_trait;
use regex::RegexBuilder;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::glob::{show, walker};
use super::parse;
use crate::context::ToolContext;
use crate::paths::Visible;
use crate::result::ToolResult;
use crate::tool::{Tool, ToolSpec};

/// The `grep` tool.
#[derive(Debug, Clone)]
pub struct GrepTool {
    /// Most matching lines returned when the input gives no limit.
    pub default_max_matches: usize,
    /// Files larger than this are skipped.
    pub max_file_bytes: u64,
    /// Matching lines are cut to this many characters.
    pub max_line_chars: usize,
}

impl Default for GrepTool {
    fn default() -> Self {
        Self {
            default_max_matches: 200,
            max_file_bytes: 10 * 1024 * 1024,
            max_line_chars: 500,
        }
    }
}

#[derive(Deserialize)]
struct Input {
    pattern: String,
    path: Option<String>,
    include: Option<String>,
    #[serde(default)]
    case_insensitive: bool,
    #[serde(default)]
    files_only: bool,
    max_matches: Option<usize>,
}

struct Search {
    regex: regex::Regex,
    include: Option<globset::GlobMatcher>,
    files_only: bool,
    max: usize,
    max_file_bytes: u64,
    max_line_chars: usize,
    /// The read rules, applied to every file.
    visible: Visible,
}

#[async_trait]
impl Tool for GrepTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "grep".to_owned(),
            description: "Search file contents with a regular expression (Rust regex syntax). \
                          Searches `path` (a directory or one file; default: the workspace \
                          root), skipping files excluded by .gitignore and .ignore and binary \
                          files, and files the read permission rules do not let it read. \
                          Returns `path:line:text` for each matching line, or only the file \
                          paths with `files_only`."
                .to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "minLength": 1, "description": "Regular expression."},
                    "path": {"type": "string", "description": "Directory or file to search. Default: the workspace root."},
                    "include": {"type": "string", "description": "Only search files whose name matches this glob, for example `*.rs`."},
                    "case_insensitive": {"type": "boolean", "default": false},
                    "files_only": {"type": "boolean", "default": false, "description": "List matching files instead of lines."},
                    "max_matches": {"type": "integer", "minimum": 1, "maximum": 5000, "description": "Most results to return."}
                },
                "required": ["pattern"],
                "additionalProperties": false
            }),
            kind: ToolKind::Search,
            read_only: true,
        }
    }

    fn title(&self, input: &Value) -> Option<String> {
        input
            .get("pattern")
            .and_then(Value::as_str)
            .map(|p| format!("Search for `{p}`"))
    }

    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult {
        let input: Input = match parse(input) {
            Ok(i) => i,
            Err(r) => return r,
        };
        let regex = match RegexBuilder::new(&input.pattern)
            .case_insensitive(input.case_insensitive)
            .build()
        {
            Ok(r) => r,
            Err(e) => return ToolResult::error(format!("Invalid regular expression: {e}")),
        };
        let include = match input.include.as_deref().map(globset::Glob::new).transpose() {
            Ok(g) => g.map(|g| g.compile_matcher()),
            Err(e) => return ToolResult::error(format!("Invalid include glob: {e}")),
        };
        let target_in = input.path.as_deref().unwrap_or(".");
        let (target, visible) = match Visible::permit_root(cx, target_in, "Search").await {
            Ok(r) => r,
            Err(r) => return r,
        };
        if !target.path.exists() {
            return ToolResult::error(format!("{} does not exist.", target.display));
        }
        let root = match std::fs::canonicalize(cx.workspace_root()) {
            Ok(r) => r,
            Err(e) => return ToolResult::error(format!("Cannot open the workspace root: {e}")),
        };
        let search = Search {
            regex,
            include,
            files_only: input.files_only,
            max: input.max_matches.unwrap_or(self.default_max_matches),
            max_file_bytes: self.max_file_bytes,
            max_line_chars: self.max_line_chars,
            visible,
        };
        let cancel = cx.cancellation();
        let path = target.path.clone();
        let found =
            tokio::task::spawn_blocking(move || run_search(&search, &root, &path, &cancel)).await;
        match found {
            Ok(Some((lines, more))) if lines.is_empty() && !more => {
                ToolResult::text(format!("No matches for `{}`.", input.pattern))
            }
            Ok(Some((lines, more))) => {
                let mut text = lines.join("\n");
                if more {
                    text.push_str("\n(more matches not shown; narrow the search)");
                }
                ToolResult::text(text)
            }
            Ok(None) => ToolResult::cancelled(),
            Err(e) => ToolResult::error(format!("The search failed: {e}")),
        }
    }
}

/// Search every file under `target`. `None` when cancelled.
fn run_search(
    s: &Search,
    root: &Path,
    target: &Path,
    cancel: &CancellationToken,
) -> Option<(Vec<String>, bool)> {
    let mut out = Vec::new();
    for entry in walker(target).build() {
        if cancel.is_cancelled() {
            return None;
        }
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Some(m) = &s.include
            && !path.file_name().is_some_and(|n| m.is_match(n))
        {
            continue;
        }
        if !s.visible.shows(path) {
            continue;
        }
        if entry.metadata().map(|m| m.len()).unwrap_or(0) > s.max_file_bytes {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if bytes[..bytes.len().min(8192)].contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let shown = show(root, path);
        for (i, line) in text.lines().enumerate() {
            if !s.regex.is_match(line) {
                continue;
            }
            if out.len() >= s.max {
                return Some((out, true));
            }
            if s.files_only {
                out.push(shown.clone());
                break;
            }
            let line = if line.chars().count() > s.max_line_chars {
                let cut: String = line.chars().take(s.max_line_chars).collect();
                format!("{cut} [line cut]")
            } else {
                line.to_owned()
            };
            out.push(format!("{shown}:{}:{line}", i + 1));
        }
    }
    Some((out, false))
}
