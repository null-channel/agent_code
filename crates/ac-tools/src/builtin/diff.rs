//! Unified diffs for the file-changing tools.

use ac_protocol::model::{ToolContent, ToolDiff};
use similar::{ChangeTag, TextDiff};

/// A `diff` content block for a change from `old` to `new`.
pub(crate) fn diff_block(display_path: &str, old: &str, new: &str) -> ToolContent {
    let diff = TextDiff::from_lines(old, new);
    let mut added = 0u32;
    let mut removed = 0u32;
    for change in diff.iter_all_changes() {
        match change.tag() {
            ChangeTag::Insert => added += 1,
            ChangeTag::Delete => removed += 1,
            ChangeTag::Equal => {}
        }
    }
    let unified = diff
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{display_path}"), &format!("b/{display_path}"))
        .to_string();
    ToolContent::Diff(ToolDiff {
        path: display_path.to_owned(),
        unified,
        added,
        removed,
        truncated: false,
    })
}

/// The unified text of a diff block, for the model.
pub(crate) fn unified_text(block: &ToolContent) -> &str {
    match block {
        ToolContent::Diff(d) => &d.unified,
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_lines() {
        let block = diff_block("f.txt", "a\nb\nc\n", "a\nB\nc\nd\n");
        let ToolContent::Diff(d) = block else {
            panic!("not a diff")
        };
        assert_eq!(d.added, 2);
        assert_eq!(d.removed, 1);
        assert!(d.unified.contains("--- a/f.txt"));
        assert!(d.unified.contains("+B"));
    }
}
