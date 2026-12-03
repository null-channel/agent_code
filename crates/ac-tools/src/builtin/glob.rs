//! `glob`: find files by name pattern, respecting ignore files.

use std::path::{Path, PathBuf};

use ac_protocol::model::ToolKind;
use async_trait::async_trait;
use globset::GlobBuilder;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::parse;
use crate::context::ToolContext;
use crate::paths::Visible;
use crate::result::ToolResult;
use crate::tool::{Tool, ToolSpec};

/// The `glob` tool.
#[derive(Debug, Clone)]
pub struct GlobTool {
    /// Most paths returned.
    pub max_results: usize,
}

impl Default for GlobTool {
    fn default() -> Self {
        Self { max_results: 1000 }
    }
}

#[derive(Deserialize)]
struct Input {
    pattern: String,
    path: Option<String>,
}

/// A directory walker that respects `.gitignore`, `.ignore` and git's
/// exclude files (also outside a git repository), shows hidden files and
/// skips `.git`.
pub(super) fn walker(dir: &Path) -> ignore::WalkBuilder {
    let mut b = ignore::WalkBuilder::new(dir);
    b.hidden(false)
        .require_git(false)
        .follow_links(false)
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(|e| !e.file_name().eq_ignore_ascii_case(".git"));
    b
}

/// How a found path is shown: relative to the workspace root when inside it.
pub(super) fn show(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) => rel.to_string_lossy().into_owned(),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

#[async_trait]
impl Tool for GlobTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "glob".to_owned(),
            description: format!(
                "Find files whose path matches a glob pattern such as `**/*.rs` or \
                 `src/**/mod.rs`, relative to `path` (default: the workspace root). Files \
                 excluded by .gitignore and .ignore, and files the read permission rules \
                 do not let it read, are skipped. Returns at most {} paths, \
                 sorted.",
                self.max_results
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "minLength": 1, "description": "Glob pattern, matched against paths relative to `path`."},
                    "path": {"type": "string", "description": "Directory to search. Default: the workspace root."}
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
            .map(|p| format!("Find `{p}`"))
    }

    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult {
        let input: Input = match parse(input) {
            Ok(i) => i,
            Err(r) => return r,
        };
        let dir_in = input.path.as_deref().unwrap_or(".");
        let (dir, visible) = match Visible::permit_root(cx, dir_in, "Search").await {
            Ok(r) => r,
            Err(r) => return r,
        };
        if !dir.path.is_dir() {
            return ToolResult::error(format!("{} is not a directory.", dir.display));
        }
        let matcher = match GlobBuilder::new(&input.pattern)
            .literal_separator(true)
            .build()
        {
            Ok(g) => g.compile_matcher(),
            Err(e) => return ToolResult::error(format!("Invalid glob pattern: {e}")),
        };
        let root = match std::fs::canonicalize(cx.workspace_root()) {
            Ok(r) => r,
            Err(e) => return ToolResult::error(format!("Cannot open the workspace root: {e}")),
        };
        let cancel = cx.cancellation();
        let max = self.max_results;
        let search_dir = dir.path.clone();
        let found = tokio::task::spawn_blocking(move || {
            collect(&search_dir, &matcher, &visible, max, &cancel).map(|(paths, more)| {
                let shown: Vec<String> = paths.iter().map(|p| show(&root, p)).collect();
                (shown, more)
            })
        })
        .await;
        let (paths, more) = match found {
            Ok(Some(v)) => v,
            Ok(None) => return ToolResult::cancelled(),
            Err(e) => return ToolResult::error(format!("The search failed: {e}")),
        };
        if paths.is_empty() {
            return ToolResult::text(format!("No files match `{}`.", input.pattern));
        }
        let mut text = paths.join("\n");
        if more {
            text.push_str(&format!(
                "\n(showing the first {max} matches; narrow the pattern to see the rest)"
            ));
        }
        ToolResult::text(text)
    }
}

/// Walk `dir` and collect matching files, sorted. `None` when cancelled.
fn collect(
    dir: &Path,
    matcher: &globset::GlobMatcher,
    visible: &Visible,
    max: usize,
    cancel: &CancellationToken,
) -> Option<(Vec<PathBuf>, bool)> {
    let mut out = Vec::new();
    let mut more = false;
    for entry in walker(dir).build() {
        if cancel.is_cancelled() {
            return None;
        }
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(dir) else {
            continue;
        };
        if matcher.is_match(rel) && visible.shows(entry.path()) {
            if out.len() >= max {
                more = true;
                break;
            }
            out.push(entry.path().to_path_buf());
        }
    }
    out.sort();
    Some((out, more))
}
