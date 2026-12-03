//! Reading a file as it was at a checkpoint.

use ac_protocol::methods::FsReadResult;
use ac_protocol::model::LineRange;

use crate::checkpoint::Repo;
use crate::error::{GitError, Result, WorkspaceError};
use crate::fs::path::RelPath;
use crate::fs::read::{read_capped, render};

/// Reads `rel` (relative to the workspace root) from `commit`. The content
/// is the blob as stored, without smudge filters (so no filter can reach the
/// network). A symbolic link reads as its target path.
pub(crate) fn read_blob(
    repo: &Repo<'_>,
    commit: &str,
    rel: &RelPath,
    raw: &str,
    range: Option<&LineRange>,
    cap: u64,
) -> Result<FsReadResult> {
    let not_file = || WorkspaceError::WrongKind {
        field: "path".to_owned(),
        path: raw.to_owned(),
        expected: "file",
    };
    if rel.is_root() {
        return Err(not_file());
    }
    let full = format!("{}{}", repo.info.prefix, rel.as_string());
    // `ls-tree` with the path after `--`, taken literally, rather than
    // `<commit>:<path>`: a path is then never read as revision syntax or an
    // option, whatever it contains.
    let listing = repo
        .top_cmd()
        .args([
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            "-l",
            "--full-tree",
            commit,
            "--",
            &full,
        ])
        .output()?;
    let Some((kind, oid, size)) = find_entry(&listing, full.as_bytes()) else {
        return Err(WorkspaceError::PathNotFound {
            field: "path".to_owned(),
            path: raw.to_owned(),
        });
    };
    // A tree is a directory; a submodule entry (`commit`) names a commit of
    // another repository.
    if kind != "blob" {
        return Err(not_file());
    }
    let size: u64 = size.parse().map_err(|_| GitError::Parse {
        command: "ls-tree -l".to_owned(),
        detail: format!("size `{size}` of `{full}`"),
    })?;
    let mut child = repo.top_cmd().args(["cat-file", "blob", oid]).stream()?;
    let read = read_capped(&mut child, range, cap);
    // Fails when git exited unsuccessfully after the output ended, so a
    // failure part way through never passes for complete content.
    child.finish()?;
    let (bytes, truncated) =
        read.map_err(|e| WorkspaceError::io(format!("reading `{raw}` at a checkpoint"), e))?;
    if range.is_none() && !truncated && bytes.len() as u64 != size {
        return Err(GitError::Parse {
            command: format!("cat-file blob {oid}"),
            detail: format!("read {} bytes of a {size}-byte blob", bytes.len()),
        }
        .into());
    }
    Ok(render(rel.as_string(), bytes, size, truncated))
}

/// The type, id and size of the entry for exactly `path` in the output of
/// `ls-tree -z -l` (`<mode> <type> <id> <size>\t<path>`, the size padded
/// with spaces).
fn find_entry<'o>(listing: &'o [u8], path: &[u8]) -> Option<(&'o str, &'o str, &'o str)> {
    listing.split(|b| *b == 0).find_map(|rec| {
        let tab = rec.iter().position(|b| *b == b'\t')?;
        if &rec[tab + 1..] != path {
            return None;
        }
        let head = std::str::from_utf8(&rec[..tab]).ok()?;
        let mut f = head.split(' ').filter(|s| !s.is_empty()).skip(1);
        Some((f.next()?, f.next()?, f.next()?))
    })
}

#[cfg(test)]
mod tests {
    use super::find_entry;

    #[test]
    fn finds_the_exact_entry() {
        let l = b"100644 blob aaaa      12\tab\x00040000 tree bbbb       -\tabc\0";
        assert_eq!(find_entry(l, b"ab"), Some(("blob", "aaaa", "12")));
        assert_eq!(find_entry(l, b"abc"), Some(("tree", "bbbb", "-")));
        assert_eq!(find_entry(l, b"a"), None);
    }
}
