//! `fs/list`: one directory's entries, without ignored ones.

use std::cmp::Ordering;
use std::path::Path;

use ac_protocol::methods::{FsEntry, FsEntryKind, FsListResult};

use crate::error::{Result, WorkspaceError};
use crate::fs::path::resolve_existing;
use crate::fs::{FsLimits, walker};

pub(crate) fn list_dir(root: &Path, raw: &str, limits: &FsLimits) -> Result<FsListResult> {
    let (rel, real) = resolve_existing(root, "path", raw)?;
    if !real.is_dir() {
        return Err(WorkspaceError::WrongKind {
            field: "path".to_owned(),
            path: raw.to_owned(),
            expected: "directory",
        });
    }
    let mut entries = Vec::new();
    for item in walker(&real, limits).max_depth(Some(1)).build() {
        let Ok(entry) = item else {
            // An unreadable entry is left out rather than failing the list.
            continue;
        };
        if entry.depth() == 0 {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = entry.path().symlink_metadata().ok();
        let ft = meta.as_ref().map(std::fs::Metadata::file_type);
        let kind = match ft {
            Some(t) if t.is_symlink() => FsEntryKind::Symlink,
            Some(t) if t.is_dir() => FsEntryKind::Dir,
            Some(t) if t.is_file() => FsEntryKind::File,
            _ => FsEntryKind::Other,
        };
        let size = match (&kind, &meta) {
            (FsEntryKind::File, Some(m)) => Some(m.len()),
            _ => None,
        };
        entries.push(FsEntry {
            path: rel.join_name(&name),
            name,
            kind,
            size,
        });
    }
    entries.sort_by(|a, b| {
        let a_dir = a.kind == FsEntryKind::Dir;
        let b_dir = b.kind == FsEntryKind::Dir;
        match (a_dir, b_dir) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            _ => a.name.cmp(&b.name),
        }
    });
    Ok(FsListResult { entries })
}
