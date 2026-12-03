//! Keeping `git add -A` out of submodules.
//!
//! For a submodule entry whose recorded commit equals the commit checked
//! out in the submodule, `add -A` asks whether the submodule is dirty by
//! running `git status` inside it. That child process works in the
//! submodule's own repository, whose configuration, hooks directory and
//! attributes are as untrusted as the superproject's, and the overrides of
//! `harden.rs` name only the superproject's filter drivers: a clean filter
//! the submodule's configuration defines would run. No configuration or
//! option of `add` turns the check off (`add` ignores `diff.ignoreSubmodules`
//! and `submodule.<name>.ignore`).
//!
//! Git only asks when the recorded commit is unchanged. So before `add -A`,
//! every populated submodule entry of the temporary index gets a placeholder
//! id that names no commit: git then sees a changed submodule, reads the
//! commit checked out there from its refs (no child process) and records
//! it, exactly as it would have. Dirtiness does not change what a snapshot
//! records, only the commit does. An entry that still holds the placeholder
//! afterwards (the submodule has no commit checked out, or stopped being
//! populated in between) gets its original id back.

use std::path::Path;

use crate::checkpoint::Repo;
use crate::error::Result;
use crate::snapshot::parse_listing;

/// A submodule entry whose id was replaced by a placeholder.
pub(crate) struct Masked {
    path: Vec<u8>,
    oid: String,
    placeholder: String,
}

/// An id of the same length as `oid` that differs from it.
fn placeholder(oid: &str) -> String {
    let digit = if oid.bytes().all(|b| b == b'1') {
        "2"
    } else {
        "1"
    };
    digit.repeat(oid.len())
}

/// True when the submodule at `path` (relative to `top`) has a `.git` of
/// its own, which is when git would look inside it.
fn populated(top: &Path, path: &[u8]) -> bool {
    #[cfg(unix)]
    let rel = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(path).to_owned()
    };
    #[cfg(not(unix))]
    let rel = std::ffi::OsString::from(String::from_utf8_lossy(path).into_owned());
    top.join(rel).join(".git").symlink_metadata().is_ok()
}

/// One `update-index --index-info -z` record for a submodule entry.
fn record(oid: &str, path: &[u8]) -> Vec<u8> {
    let mut r = format!("160000 {oid}\t").into_bytes();
    r.extend_from_slice(path);
    r.push(0);
    r
}

impl Repo<'_> {
    /// Gives every populated submodule entry of `index` a placeholder id.
    pub(crate) fn mask_gitlinks(&self, index: &Path) -> Result<Vec<Masked>> {
        let listing = self
            .snapshot_cmd(index)
            .args(["ls-files", "-s", "-v", "-z"])
            .output()?;
        let top = &self.info.toplevel;
        let masked: Vec<Masked> = parse_listing(&listing)
            .into_iter()
            .filter(|e| {
                e.mode == "160000"
                    && e.stage == "0"
                    && !e.tag.eq_ignore_ascii_case(&b's')
                    && populated(top, e.path)
            })
            .map(|e| Masked {
                path: e.path.to_vec(),
                oid: e.oid.to_owned(),
                placeholder: placeholder(e.oid),
            })
            .collect();
        if !masked.is_empty() {
            let info = masked
                .iter()
                .flat_map(|m| record(&m.placeholder, &m.path))
                .collect();
            self.snapshot_cmd(index)
                .args(["update-index", "-z", "--index-info"])
                .stdin(info)
                .output()?;
        }
        Ok(masked)
    }

    /// Puts the original id back on every entry that still holds its
    /// placeholder.
    pub(crate) fn unmask_gitlinks(&self, index: &Path, masked: &[Masked]) -> Result<()> {
        if masked.is_empty() {
            return Ok(());
        }
        let listing = self
            .snapshot_cmd(index)
            .args(["ls-files", "-s", "-v", "-z"])
            .output()?;
        let entries = parse_listing(&listing);
        let info: Vec<u8> = masked
            .iter()
            .filter(|m| {
                entries.iter().any(|e| {
                    e.path == m.path.as_slice() && e.mode == "160000" && e.oid == m.placeholder
                })
            })
            .flat_map(|m| record(&m.oid, &m.path))
            .collect();
        if !info.is_empty() {
            self.snapshot_cmd(index)
                .args(["update-index", "-z", "--index-info"])
                .stdin(info)
                .output()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::placeholder;

    #[test]
    fn placeholders_differ_from_the_id() {
        let a = "1".repeat(40);
        assert_eq!(placeholder(&a), "2".repeat(40));
        assert_eq!(placeholder(&"ab".repeat(32)), "1".repeat(64));
    }
}
