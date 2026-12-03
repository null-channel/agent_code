//! Conversions between ACP v1 shapes and ours that need no session state.

use std::collections::HashMap;

use ac_driver_api::lower::{render_diagnostics, render_file, render_selection};
use ac_protocol::driver::{DriverError, McpServer};
use ac_protocol::model::{
    ContentBlock, PermissionOptionKind, PlanEntry, PlanEntryStatus, StopReason, ToolContent,
    ToolDiff, ToolKind, ToolLocation, ToolTerminal,
};
use agent_client_protocol::v1::schema as acp;
use similar::{ChangeTag, TextDiff};

/// What we know about a terminal the agent created through us.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TermInfo {
    /// The command line as shown.
    pub command: String,
    /// The working directory as the agent gave it.
    pub cwd: Option<String>,
    /// The output seen so far.
    pub output: String,
    /// The host cut the output to its byte limit.
    pub truncated: bool,
    /// The exit code, once it exited with one.
    pub exit_code: Option<i32>,
    /// It exited (by code or signal).
    pub exited: bool,
    /// The agent released it.
    pub released: bool,
}

/// Our tool kind for an ACP tool kind.
pub(crate) fn tool_kind(k: &acp::ToolKind) -> ToolKind {
    match k {
        acp::ToolKind::Read => ToolKind::Read,
        acp::ToolKind::Edit => ToolKind::Edit,
        acp::ToolKind::Delete => ToolKind::Delete,
        acp::ToolKind::Move => ToolKind::Move,
        acp::ToolKind::Search => ToolKind::Search,
        acp::ToolKind::Execute => ToolKind::Execute,
        acp::ToolKind::Think => ToolKind::Think,
        acp::ToolKind::Fetch => ToolKind::Fetch,
        _ => ToolKind::Other,
    }
}

/// Text for a content block in a message, thought or tool output. Media
/// and resources become short references.
pub(crate) fn content_text(c: &acp::ContentBlock) -> String {
    match c {
        acp::ContentBlock::Text(t) => t.text.clone(),
        acp::ContentBlock::Image(i) => match &i.uri {
            Some(uri) => format!("[image: {uri}]"),
            None => format!("[image: {}]", i.mime_type),
        },
        acp::ContentBlock::Audio(a) => format!("[audio: {}]", a.mime_type),
        acp::ContentBlock::ResourceLink(l) => {
            format!("[{}]({})", l.title.as_ref().unwrap_or(&l.name), l.uri)
        }
        acp::ContentBlock::Resource(r) => match &r.resource {
            acp::EmbeddedResourceResource::TextResourceContents(t) => t.text.clone(),
            acp::EmbeddedResourceResource::BlobResourceContents(b) => {
                format!("[resource: {}]", b.uri)
            }
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// A unified diff of `old` to `new` for `path`, with line counts.
pub(crate) fn diff(path: &str, old: Option<&str>, new: &str) -> ToolDiff {
    let old = old.unwrap_or("");
    let d = TextDiff::from_lines(old, new);
    let (mut added, mut removed) = (0u32, 0u32);
    for change in d.iter_all_changes() {
        match change.tag() {
            ChangeTag::Insert => added = added.saturating_add(1),
            ChangeTag::Delete => removed = removed.saturating_add(1),
            ChangeTag::Equal => {}
        }
    }
    let unified = d
        .unified_diff()
        .header(&format!("a/{path}"), &format!("b/{path}"))
        .to_string();
    ToolDiff {
        path: path.to_owned(),
        unified,
        added,
        removed,
        truncated: false,
    }
}

/// Tool call content: text, diffs and terminals (with what we know of
/// their output).
pub(crate) fn tool_content(
    content: &[acp::ToolCallContent],
    terminals: &HashMap<String, TermInfo>,
) -> Vec<ToolContent> {
    let mut out = Vec::new();
    for c in content {
        match c {
            acp::ToolCallContent::Content(c) => {
                let text = content_text(&c.content);
                if !text.is_empty() {
                    out.push(ToolContent::text(text));
                }
            }
            acp::ToolCallContent::Diff(d) => out.push(ToolContent::Diff(diff(
                &d.path.to_string_lossy(),
                d.old_text.as_deref(),
                &d.new_text,
            ))),
            acp::ToolCallContent::Terminal(t) => {
                let id = t.terminal_id.to_string();
                let block = match terminals.get(&id) {
                    Some(info) => ToolTerminal {
                        command: info.command.clone(),
                        cwd: info.cwd.clone(),
                        output: info.output.clone(),
                        exit_code: info.exit_code,
                        truncated: info.truncated,
                    },
                    None => ToolTerminal {
                        command: format!("terminal {id}"),
                        cwd: None,
                        output: String::new(),
                        exit_code: None,
                        truncated: false,
                    },
                };
                out.push(ToolContent::Terminal(block));
            }
            _ => {}
        }
    }
    out
}

/// The ids of the terminals a tool call embeds, in order.
pub(crate) fn terminal_ids(content: &[acp::ToolCallContent]) -> Vec<String> {
    content
        .iter()
        .filter_map(|c| match c {
            acp::ToolCallContent::Terminal(t) => Some(t.terminal_id.to_string()),
            _ => None,
        })
        .collect()
}

/// Tool locations.
pub(crate) fn locations(l: &[acp::ToolCallLocation]) -> Vec<ToolLocation> {
    l.iter()
        .map(|l| ToolLocation {
            path: l.path.to_string_lossy().into_owned(),
            line: l.line,
        })
        .collect()
}

/// Plan entries.
pub(crate) fn plan_entries(entries: &[acp::PlanEntry]) -> Vec<PlanEntry> {
    entries
        .iter()
        .map(|e| PlanEntry {
            text: e.content.clone(),
            status: match e.status {
                acp::PlanEntryStatus::InProgress => PlanEntryStatus::InProgress,
                acp::PlanEntryStatus::Completed => PlanEntryStatus::Completed,
                _ => PlanEntryStatus::Pending,
            },
        })
        .collect()
}

/// Our permission option kind for an ACP one.
pub(crate) fn permission_kind(k: &acp::PermissionOptionKind) -> PermissionOptionKind {
    match k {
        acp::PermissionOptionKind::AllowOnce => PermissionOptionKind::AllowOnce,
        acp::PermissionOptionKind::AllowAlways => PermissionOptionKind::AllowAlways,
        acp::PermissionOptionKind::RejectAlways => PermissionOptionKind::DenyAlways,
        _ => PermissionOptionKind::Deny,
    }
}

/// Our stop reason for an ACP one.
pub(crate) fn stop_reason(r: &acp::StopReason) -> StopReason {
    match r {
        acp::StopReason::EndTurn => StopReason::EndTurn,
        acp::StopReason::Cancelled => StopReason::Interrupted,
        acp::StopReason::Refusal => StopReason::Refusal,
        acp::StopReason::MaxTurnRequests => StopReason::MaxTurns,
        _ => StopReason::Other,
    }
}

fn file_uri(path: &str, cwd: &str) -> String {
    let p = std::path::Path::new(path);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::path::Path::new(cwd).join(p)
    };
    let mut uri = String::from("file://");
    // Percent-encode everything but unreserved characters and `/`, so a
    // space, `#`, `?` or `%` in a path stays part of the path.
    for b in abs.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// The user's input as an ACP prompt: text stays text, a whole-file
/// reference becomes a `resource_link` (the baseline every ACP agent
/// accepts), selections, ranged file references and diagnostics use the
/// shared rendering, and images become image blocks. Errors with
/// `unsupported` (`images`) for an image when the agent takes none.
pub(crate) fn prompt(
    input: &[ContentBlock],
    cwd: &str,
    images: bool,
) -> Result<Vec<acp::ContentBlock>, DriverError> {
    let mut out = Vec::new();
    for block in input {
        match block {
            ContentBlock::Text(t) => out.push(acp::ContentBlock::Text(acp::TextContent::new(
                t.text.clone(),
            ))),
            ContentBlock::File(f) if f.range.is_none() => {
                let name = std::path::Path::new(&f.path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| f.path.clone());
                out.push(acp::ContentBlock::ResourceLink(acp::ResourceLink::new(
                    name,
                    file_uri(&f.path, cwd),
                )));
            }
            ContentBlock::File(f) => out.push(text_block(render_file(f))),
            ContentBlock::Selection(s) => out.push(text_block(render_selection(s))),
            ContentBlock::Diagnostics(d) => out.push(text_block(render_diagnostics(d))),
            ContentBlock::Image(i) => {
                if !images {
                    return Err(DriverError::Unsupported {
                        capability: "images".into(),
                    });
                }
                // An image without its bytes (left out of a stored item)
                // cannot be sent; refuse it rather than drop it unseen.
                let Some(data) = &i.data else {
                    return Err(DriverError::InvalidParams {
                        message: "an image in the input has no data; send the image itself".into(),
                    });
                };
                out.push(acp::ContentBlock::Image(acp::ImageContent::new(
                    data.clone(),
                    i.media_type.clone(),
                )));
            }
            other => tracing::debug!("skipping an input block of type `{}`", other.tag()),
        }
    }
    Ok(out)
}

fn text_block(text: String) -> acp::ContentBlock {
    acp::ContentBlock::Text(acp::TextContent::new(text))
}

/// The MCP servers to pass to the agent: stdio always, HTTP and SSE when the
/// agent advertises them; others are skipped.
pub(crate) fn mcp_servers(
    servers: &[McpServer],
    caps: &acp::McpCapabilities,
) -> Vec<acp::McpServer> {
    let mut out = Vec::new();
    for s in servers {
        match s {
            McpServer::Stdio(s) => {
                let Some((program, args)) = s.command.split_first() else {
                    continue;
                };
                let env = s
                    .env
                    .iter()
                    .map(|(k, v)| acp::EnvVariable::new(k.clone(), v.clone()))
                    .collect();
                out.push(acp::McpServer::Stdio(
                    acp::McpServerStdio::new(s.name.clone(), program.clone())
                        .args(args.to_vec())
                        .env(env),
                ));
            }
            McpServer::Http(s) if caps.http => {
                let headers = s
                    .headers
                    .iter()
                    .map(|(k, v)| acp::HttpHeader::new(k.clone(), v.clone()))
                    .collect();
                out.push(acp::McpServer::Http(
                    acp::McpServerHttp::new(s.name.clone(), s.url.clone()).headers(headers),
                ));
            }
            McpServer::Sse(s) if caps.sse => {
                let headers = s
                    .headers
                    .iter()
                    .map(|(k, v)| acp::HttpHeader::new(k.clone(), v.clone()))
                    .collect();
                out.push(acp::McpServer::Sse(
                    acp::McpServerSse::new(s.name.clone(), s.url.clone()).headers(headers),
                ));
            }
            other => tracing::debug!(
                "skipping MCP server {:?}: the agent does not take its transport",
                other.name()
            ),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diffs_count_lines() {
        let d = diff("a.txt", Some("one\ntwo\n"), "one\nthree\nfour\n");
        assert_eq!((d.added, d.removed), (2, 1));
        assert!(d.unified.contains("--- a/a.txt"));
        assert!(d.unified.contains("+three"));
        let created = diff("b.txt", None, "x\n");
        assert_eq!((created.added, created.removed), (1, 0));
    }

    #[test]
    fn prompts_keep_text_and_link_files() {
        let input = vec![
            ContentBlock::text("hi"),
            ContentBlock::File(ac_protocol::model::FileBlock {
                path: "src/lib.rs".into(),
                range: None,
            }),
        ];
        let p = prompt(&input, "/w", false).unwrap();
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v[0]["type"], "text");
        assert_eq!(v[1]["type"], "resource_link");
        assert_eq!(v[1]["uri"], "file:///w/src/lib.rs");
        assert_eq!(v[1]["name"], "lib.rs");
    }

    #[test]
    fn file_links_are_percent_encoded() {
        assert_eq!(
            file_uri("my dir/a#b?c%d é.rs", "/w"),
            "file:///w/my%20dir/a%23b%3Fc%25d%20%C3%A9.rs"
        );
        assert_eq!(file_uri("/abs/x-y_z.~rs", "/w"), "file:///abs/x-y_z.~rs");
    }

    #[test]
    fn images_need_the_capability() {
        let input = vec![ContentBlock::Image(ac_protocol::model::ImageBlock {
            media_type: "image/png".into(),
            data: Some("AAAA".into()),
            size: None,
        })];
        assert!(prompt(&input, "/w", false).is_err());
        let v = serde_json::to_value(prompt(&input, "/w", true).unwrap()).unwrap();
        assert_eq!(v[0]["mimeType"], "image/png");
    }

    #[test]
    fn an_image_without_data_is_refused_not_dropped() {
        let input = vec![
            ContentBlock::text("look"),
            ContentBlock::Image(ac_protocol::model::ImageBlock {
                media_type: "image/png".into(),
                data: None,
                size: Some(10),
            }),
        ];
        let err = prompt(&input, "/w", true).unwrap_err();
        assert!(matches!(err, DriverError::InvalidParams { .. }), "{err:?}");
    }

    #[test]
    fn terminal_content_carries_the_truncated_flag() {
        let mut terminals = HashMap::new();
        terminals.insert(
            "t1".to_owned(),
            TermInfo {
                command: "yes".into(),
                output: "y\ny\n".into(),
                truncated: true,
                ..TermInfo::default()
            },
        );
        let content = vec![acp::ToolCallContent::Terminal(acp::Terminal::new("t1"))];
        match tool_content(&content, &terminals).as_slice() {
            [ToolContent::Terminal(t)] => {
                assert!(t.truncated);
                assert_eq!(t.output, "y\ny\n");
            }
            other => panic!("{other:?}"),
        }
    }
}
