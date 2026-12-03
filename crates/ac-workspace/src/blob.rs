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
    let Some(oid) = repo
        .top_cmd()
        .args(["rev-parse", "--verify", "-q", &format!("{commit}:{full}")])
        .probe()?
    else {
        return Err(WorkspaceError::PathNotFound {
            field: "path".to_owned(),
            path: raw.to_owned(),
        });
    };
    let check = repo
        .top_cmd()
        .args(["cat-file", "--batch-check"])
        .stdin(format!("{oid}\n").into_bytes())
        .text()?;
    // A submodule entry names a commit of another repository, which this
    // object store does not hold: git reports it as missing.
    if check.ends_with(" missing") {
        return Err(not_file());
    }
    let mut f = check.split(' ');
    let (Some(_), Some(kind), Some(size)) = (f.next(), f.next(), f.next()) else {
        return Err(GitError::Parse {
            command: "cat-file --batch-check".to_owned(),
            detail: check,
        }
        .into());
    };
    if kind != "blob" {
        return Err(not_file());
    }
    let size: u64 = size.parse().map_err(|_| GitError::Parse {
        command: "cat-file --batch-check".to_owned(),
        detail: check.clone(),
    })?;
    let mut child = repo.top_cmd().args(["cat-file", "blob", &oid]).stream()?;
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
