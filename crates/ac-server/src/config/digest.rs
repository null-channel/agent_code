//! A digest of what a project's own configuration would load: the
//! `.agentcode` directory's resolved place, `config.toml` and the agent
//! files, read under the same bounds as [`super::read_project`].
//!
//! Used to notice that a turn changed the project's configuration (see
//! `crate::server::trust`), and as `project/config`'s `digest`, which
//! `project/trust` checks so that what is trusted is exactly what a person
//! previewed. Two digests are equal when the loader would see
//! the same files with the same bytes; any difference it could act on
//! (a new, removed or edited file, a directory or file now a symbolic link
//! somewhere else) changes the digest.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::paths::{AGENTS_DIR, CONFIG_FILE, PROJECT_DIR};
use super::project::ProjectFileLimits;

/// The digest of a project's own configuration files.
pub type ConfigDigest = [u8; 32];

/// Feeds one length-prefixed field, so fields cannot run into each other.
fn field(h: &mut Sha256, bytes: &[u8]) {
    h.update((bytes.len() as u64).to_le_bytes());
    h.update(bytes);
}

/// Which inode a path is and when it last changed, for [`project_config_stamp`].
fn stamp(h: &mut Sha256, meta: &std::fs::Metadata) {
    use std::os::unix::fs::MetadataExt;
    for n in [
        meta.dev(),
        meta.ino(),
        meta.ctime() as u64,
        meta.ctime_nsec() as u64,
        meta.mtime() as u64,
        meta.mtime_nsec() as u64,
    ] {
        h.update(n.to_le_bytes());
    }
}

/// What a path is, its resolved place and (for a regular file) its first
/// `max + 1` bytes. With `stamped`, also which inodes the path and its
/// target are and when they last changed.
fn entry(h: &mut Sha256, path: &Path, max: usize, stamped: bool) {
    let Ok(link) = std::fs::symlink_metadata(path) else {
        field(h, b"absent");
        return;
    };
    field(h, if link.is_symlink() { b"link" } else { b"here" });
    if stamped {
        stamp(h, &link);
    }
    match std::fs::canonicalize(path) {
        Ok(c) => field(h, c.as_os_str().as_encoded_bytes()),
        Err(_) => field(h, b"unresolved"),
    }
    // Checked before opening: opening a FIFO would wait for a writer.
    let Ok(meta) = std::fs::metadata(path) else {
        field(h, b"dangling");
        return;
    };
    if stamped {
        stamp(h, &meta);
    }
    if meta.is_dir() {
        field(h, b"dir");
        return;
    }
    if !meta.is_file() {
        field(h, b"special");
        return;
    }
    field(h, &meta.len().to_le_bytes());
    let mut bytes = Vec::new();
    match std::fs::File::open(path) {
        Ok(f) => {
            if f.take(max as u64 + 1).read_to_end(&mut bytes).is_err() {
                field(h, b"unreadable");
            }
        }
        Err(_) => field(h, b"unopened"),
    }
    field(h, &bytes);
}

/// The digest of `<root>/.agentcode/config.toml` and the agent files the
/// loader would read (the first `max_agent_files` `*.md` by name), with
/// where the root, `.agentcode` and each file resolve. Synchronous: call it
/// on a blocking thread.
pub fn project_config_digest(root: &Path, limits: ProjectFileLimits) -> ConfigDigest {
    digest_with(root, limits, false)
}

/// Like [`project_config_digest`], also covering which inode every path
/// read is and when it last changed. Two equal stamps taken around a read
/// mean nothing the read looked at was written, renamed or replaced in
/// between, even when it was changed and changed back (which the content
/// digest alone cannot see): `project/config` uses it so that what it shows
/// is exactly what its digest covers.
pub fn project_config_stamp(root: &Path, limits: ProjectFileLimits) -> ConfigDigest {
    digest_with(root, limits, true)
}

fn digest_with(root: &Path, limits: ProjectFileLimits, stamped: bool) -> ConfigDigest {
    let mut h = Sha256::new();
    let max = limits.max_file_bytes;
    // The loader only reads inside the resolved root.
    match std::fs::canonicalize(root) {
        Ok(c) => field(&mut h, c.as_os_str().as_encoded_bytes()),
        Err(_) => field(&mut h, b"no root"),
    }
    let dir = root.join(PROJECT_DIR);
    entry(&mut h, &dir, max, stamped);
    entry(&mut h, &dir.join(CONFIG_FILE), max, stamped);
    let agents = dir.join(AGENTS_DIR);
    entry(&mut h, &agents, max, stamped);
    let all: Vec<std::ffi::OsString> = std::fs::read_dir(&agents)
        .map(|rd| rd.filter_map(Result::ok).map(|e| e.file_name()).collect())
        .unwrap_or_default();
    // The files the loader reads, chosen as it chooses them (see
    // `project::agent_paths`): a UTF-8 name with the extension `md`, not
    // hidden, the first `max_agent_files` by name.
    let mut names: Vec<String> = all
        .iter()
        .filter(|n| Path::new(n).extension().is_some_and(|x| x == "md"))
        .filter_map(|n| n.to_str().map(str::to_owned))
        .filter(|n| !n.starts_with('.') && n != ".md")
        .collect();
    names.sort();
    for name in names.iter().take(limits.max_agent_files) {
        field(&mut h, name.as_bytes());
        entry(&mut h, &agents.join(name), max, stamped);
    }
    h.finalize().into()
}

/// A digest as the protocol carries it: lower-case hexadecimal.
pub fn digest_hex(d: &ConfigDigest) -> String {
    use std::fmt::Write;
    d.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// A digest from its hexadecimal form; `None` when `s` is not one.
pub fn digest_from_hex(s: &str) -> Option<ConfigDigest> {
    let s = s.trim();
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn digest(root: &Path) -> ConfigDigest {
        project_config_digest(root, ProjectFileLimits::default())
    }

    #[test]
    fn changes_with_what_the_loader_would_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let empty = digest(root);
        assert_eq!(empty, digest(root));
        std::fs::create_dir_all(root.join(".agentcode/agents")).unwrap();
        let made = digest(root);
        assert_ne!(empty, made);
        std::fs::write(root.join(".agentcode/agents/a.md"), "x").unwrap();
        let one = digest(root);
        assert_ne!(made, one);
        std::fs::write(root.join(".agentcode/agents/a.md"), "y").unwrap();
        assert_ne!(one, digest(root));
        // Files the loader ignores do not count.
        let before = digest(root);
        std::fs::write(root.join(".agentcode/agents/notes.txt"), "z").unwrap();
        std::fs::write(root.join("README.md"), "z").unwrap();
        assert_eq!(before, digest(root));
        std::fs::write(root.join(".agentcode/config.toml"), "[mcp]\n").unwrap();
        assert_ne!(before, digest(root));
    }

    /// Names the loader skips must not shift which files are digested:
    /// with `max_agent_files` names that are not UTF-8 sorting first, the
    /// loader still reads `z.md`, so an edit to it must count.
    #[test]
    fn names_the_loader_skips_do_not_hide_a_file_it_reads() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let agents = root.join(".agentcode/agents");
        std::fs::create_dir_all(&agents).unwrap();
        let limits = ProjectFileLimits {
            max_agent_files: 2,
            ..ProjectFileLimits::default()
        };
        for b in [b"\x01\xff.md".as_slice(), b"\x02\xff.md".as_slice()] {
            std::fs::write(agents.join(std::ffi::OsStr::from_bytes(b)), "x").unwrap();
        }
        std::fs::write(agents.join("z.md"), "one").unwrap();
        let before = project_config_digest(root, limits);
        std::fs::write(agents.join("z.md"), "two").unwrap();
        assert_ne!(before, project_config_digest(root, limits));
    }

    /// What the preview never shows (environment variable and header
    /// values, the bytes of an agent's prompt) still counts.
    #[test]
    fn values_the_preview_hides_still_count() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".agentcode/agents")).unwrap();
        let cfg = |env: &str, header: &str| {
            format!(
                "[mcp.a]\ntype = \"stdio\"\ncommand = [\"x\"]\nenv = {{ K = \"{env}\" }}\n\
                 [mcp.b]\ntype = \"http\"\nurl = \"https://h\"\nheaders = {{ H = \"{header}\" }}\n"
            )
        };
        std::fs::write(root.join(".agentcode/config.toml"), cfg("1", "a")).unwrap();
        let first = digest(root);
        std::fs::write(root.join(".agentcode/config.toml"), cfg("2", "a")).unwrap();
        let env = digest(root);
        assert_ne!(first, env);
        std::fs::write(root.join(".agentcode/config.toml"), cfg("2", "b")).unwrap();
        assert_ne!(env, digest(root));
    }

    #[test]
    fn a_file_appearing_or_going_changes_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".agentcode/agents")).unwrap();
        let before = digest(root);
        std::fs::write(root.join(".agentcode/agents/a.md"), "").unwrap();
        let with = digest(root);
        assert_ne!(before, with, "an empty file still counts");
        std::fs::remove_file(root.join(".agentcode/agents/a.md")).unwrap();
        assert_eq!(before, digest(root));
    }

    /// The root itself resolving elsewhere (a project added through a
    /// symbolic link that now points at another checkout) changes it.
    #[test]
    fn where_the_root_resolves_counts() {
        let dir = tempfile::tempdir().unwrap();
        for d in ["a", "b"] {
            std::fs::create_dir_all(dir.path().join(d).join(".agentcode/agents")).unwrap();
            std::fs::write(dir.path().join(d).join(".agentcode/agents/x.md"), "same").unwrap();
        }
        let link = dir.path().join("root");
        std::os::unix::fs::symlink(dir.path().join("a"), &link).unwrap();
        let first = digest(&link);
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(dir.path().join("b"), &link).unwrap();
        assert_ne!(first, digest(&link));
    }

    /// A file changed and changed back keeps its digest but not its stamp,
    /// and the stamp holds still while nothing is written.
    #[test]
    fn the_stamp_sees_a_change_undone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".agentcode/agents")).unwrap();
        let a = root.join(".agentcode/agents/a.md");
        std::fs::write(&a, "one").unwrap();
        let limits = ProjectFileLimits::default();
        let (d, s) = (digest(root), project_config_stamp(root, limits));
        assert_eq!(s, project_config_stamp(root, limits));
        // Swapped out and back by rename, as a racing process would.
        let aside = root.join("aside");
        std::fs::rename(&a, &aside).unwrap();
        std::fs::write(&a, "two").unwrap();
        std::fs::remove_file(&a).unwrap();
        std::fs::rename(&aside, &a).unwrap();
        assert_eq!(d, digest(root));
        assert_ne!(s, project_config_stamp(root, limits));
    }

    #[test]
    fn hex_round_trips() {
        let d: ConfigDigest = std::array::from_fn(|i| i as u8 * 7);
        let h = digest_hex(&d);
        assert_eq!(h.len(), 64);
        assert_eq!(digest_from_hex(&h), Some(d));
        assert_eq!(digest_from_hex(&h.to_uppercase()), Some(d));
        assert_eq!(digest_from_hex("zz"), None);
        assert_eq!(digest_from_hex(&"é".repeat(32)), None);
    }

    #[test]
    fn a_retargeted_symbolic_link_changes_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in ["a", "b"] {
            std::fs::create_dir_all(root.join(d).join("agents")).unwrap();
            std::fs::write(root.join(d).join("agents/x.md"), "same").unwrap();
        }
        std::os::unix::fs::symlink(root.join("a"), root.join(".agentcode")).unwrap();
        let first = digest(root);
        std::fs::remove_file(root.join(".agentcode")).unwrap();
        std::os::unix::fs::symlink(root.join("b"), root.join(".agentcode")).unwrap();
        assert_ne!(first, digest(root));
    }
}
