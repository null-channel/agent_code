//! [`OriginCache`]: a project's `origin`, read when the server answers and
//! never stored, without running git for every project on every call.
//!
//! The URL is read with git (`git config --get remote.origin.url`, with the
//! overrides of `harden.rs`, so nothing in the repository runs) and kept
//! with the size and modification time of the repository's configuration
//! file. A later lookup only looks at that file again: while it is
//! unchanged the answer is reused. A directory that is not a repository is
//! looked at again after [`NOT_A_REPO_TTL`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use ac_protocol::model::ProjectRemote;

use crate::git::{Git, GitConfig};
use crate::remote_url::project_remote;

/// How long "not a git repository" is believed.
pub const NOT_A_REPO_TTL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    file: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    fn of(file: PathBuf) -> Option<Self> {
        let meta = std::fs::metadata(&file).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            file,
        })
    }
}

#[derive(Debug, Clone)]
struct Entry {
    stamp: Option<Stamp>,
    read_at: Instant,
    remote: Option<ProjectRemote>,
}

/// Remotes by project root.
#[derive(Debug, Default)]
pub struct OriginCache {
    entries: Mutex<HashMap<PathBuf, Entry>>,
}

impl OriginCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// The `origin` of the repository at `root`, credentials removed.
    /// `None` when `root` is not in a git repository or it has no `origin`.
    /// Blocking: runs git when the cached answer may be stale.
    pub fn get(&self, git: &GitConfig, root: &Path) -> Option<ProjectRemote> {
        let cached = self
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(root)
            .cloned();
        if let Some(e) = cached {
            let fresh = match &e.stamp {
                Some(s) => Stamp::of(s.file.clone()).as_ref() == Some(s),
                None => e.read_at.elapsed() < NOT_A_REPO_TTL,
            };
            if fresh {
                return e.remote;
            }
        }
        if !root.is_dir() {
            self.forget(root);
            return None;
        }
        let entry = read(git, root);
        let remote = entry.remote.clone();
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(root.to_path_buf(), entry);
        remote
    }

    /// Forgets what is known about `root` (after the call changed its
    /// remote, or removed it).
    pub fn forget(&self, root: &Path) {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(root);
    }
}

fn read(git: &GitConfig, root: &Path) -> Entry {
    let not_repo = Entry {
        stamp: None,
        read_at: Instant::now(),
        remote: None,
    };
    let dirs = Git::new(git, root)
        .no_filters()
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
            "--show-toplevel",
        ])
        .probe();
    let Ok(Some(dirs)) = dirs else {
        return not_repo;
    };
    let mut lines = dirs.lines();
    let (Some(common), Some(top)) = (lines.next(), lines.next()) else {
        return not_repo;
    };
    // Stamped before reading, so a change made while reading is seen next
    // time.
    let stamp = Stamp::of(Path::new(common).join("config"));
    let url = Git::new(git, root)
        .no_filters()
        .args(["config", "--get", "remote.origin.url"])
        .probe()
        .ok()
        .flatten();
    Entry {
        remote: url.and_then(|u| project_remote(&u, Some(Path::new(top)))),
        read_at: Instant::now(),
        stamp,
    }
}
