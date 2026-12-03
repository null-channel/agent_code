//! A digest of what a project's own configuration would load: the
//! `.agentcode` directory's resolved place, `config.toml` and the agent
//! files, read under the same bounds as [`super::read_project`].
//!
//! Used to notice that a turn changed the project's configuration (see
//! `crate::server::trust`). Two digests are equal when the loader would see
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

/// What a path is, its resolved place and (for a regular file) its first
/// `max + 1` bytes.
fn entry(h: &mut Sha256, path: &Path, max: usize) {
    let Ok(link) = std::fs::symlink_metadata(path) else {
        field(h, b"absent");
        return;
    };
    field(h, if link.is_symlink() { b"link" } else { b"here" });
    match std::fs::canonicalize(path) {
        Ok(c) => field(h, c.as_os_str().as_encoded_bytes()),
        Err(_) => field(h, b"unresolved"),
    }
    // Checked before opening: opening a FIFO would wait for a writer.
    let Ok(meta) = std::fs::metadata(path) else {
        field(h, b"dangling");
        return;
    };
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
/// where each resolves. Synchronous: call it on a blocking thread.
pub fn project_config_digest(root: &Path, limits: ProjectFileLimits) -> ConfigDigest {
    let mut h = Sha256::new();
    let max = limits.max_file_bytes;
    let dir = root.join(PROJECT_DIR);
    entry(&mut h, &dir, max);
    entry(&mut h, &dir.join(CONFIG_FILE), max);
    let agents = dir.join(AGENTS_DIR);
    entry(&mut h, &agents, max);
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
        entry(&mut h, &agents.join(name), max);
    }
    h.finalize().into()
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
