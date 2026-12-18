//! Writing the working tree as a tree object, for checkpoints, diffs against
//! `now` and revert.
//!
//! A snapshot is built in a temporary index file, seeded from a copy of the
//! user's index (for its stat cache and its skip-worktree bits) or, when the
//! copy cannot be used, from `HEAD`, then `git add -A`: every tracked file
//! plus every untracked file that is not ignored.
//!
//! In a sparse checkout the files outside the cone are absent from the disk
//! and marked skip-worktree in the index. `add -A` leaves such entries alone,
//! so a snapshot from the copied index keeps them as they are in the index;
//! this is checked after every such snapshot. A snapshot seeded from `HEAD`
//! has no skip-worktree bits and would record every file outside the cone as
//! deleted, so in a sparse checkout that path fails with
//! [`WorkspaceError::SparseCheckout`] instead.
//!
//! The copied index is a stat cache, and a stat cache can lie: an edit that
//! keeps a file's size and lands in the same second as the moment the index
//! recorded it leaves the entry's stat data matching (the racy-index
//! problem). Git guards against this by treating an entry as "racily clean",
//! and comparing its content, when the entry is not older than the index file
//! itself; that guard reads the index file's modification time. A plain copy
//! would carry the time of the copy and switch the guard off, so the copy
//! gets the original's time less [`RACY_MARGIN`] (see [`copy_index`]): every
//! entry recorded close to when the index was written is compared by
//! content. Settings that would make git trust stat data more (a repository's
//! `core.trustctime=false`, `core.checkStat=minimal`, `core.ignoreStat`, the
//! untracked cache, fsmonitor) are overridden for snapshot commands, so a
//! snapshot is right however fast the edits before it were.
//!
//! No filter driver runs (see `harden.rs`), so a snapshot holds each file's
//! bytes as they are on disk. The user's index, though, holds for a
//! filtered file the id of what the filter made of it (for Git LFS, the
//! pointer), and trusting its stat data would keep that id for every
//! filtered file that did not change. So in the copy, every entry whose
//! `filter` attribute names a configured driver loses its stat data first
//! (`update-index --index-info` with the same mode and id), and `add -A`
//! hashes its content as it is on disk. A repository with no filter drivers
//! pays nothing for this.
//!
//! A populated submodule is a repository of its own, with its own
//! configuration and attributes that the overrides of `harden.rs` do not
//! cover. `add -A` would run `git status` inside each submodule whose
//! recorded commit is unchanged, to see whether it is dirty; `gitlink.rs`
//! keeps it from doing so.

use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use crate::checkpoint::Repo;
use crate::error::{Result, WorkspaceError};
use crate::git::Git;

/// How long before the user's index was written an entry must have been
/// recorded for its stat data to be trusted. Entries newer than that are
/// compared by content. It covers the time between git reading a file's stat
/// data and writing the index, and file systems that keep times in whole
/// seconds or two.
pub(crate) const RACY_MARGIN: Duration = Duration::from_secs(3);

/// The earliest index time that keeps git's racy check on: git skips the
/// check when the index time is zero.
const EARLIEST_INDEX_TIME: Duration = Duration::from_secs(1);

/// Copies the user's index to `copy` and gives the copy the original's
/// modification time less [`RACY_MARGIN`], so git compares by content every
/// entry it cannot trust (see the module documentation).
pub(crate) fn copy_index(user: &Path, copy: &Path) -> std::io::Result<()> {
    // Read the time before copying: if the index is rewritten in between,
    // the copy is newer than the time it gets, which only makes git compare
    // more entries by content. The other order could make it compare fewer.
    let written = std::fs::metadata(user)?.modified()?;
    std::fs::copy(user, copy)?;
    let earliest = UNIX_EPOCH + EARLIEST_INDEX_TIME;
    let stamp = written
        .checked_sub(RACY_MARGIN)
        .filter(|t| *t > earliest)
        .unwrap_or(earliest);
    OpenOptions::new()
        .write(true)
        .open(copy)?
        .set_modified(stamp)
}

impl<'a> Repo<'a> {
    /// Writes the working tree (tracked plus untracked, not ignored) as a
    /// tree object and returns its id. Touches nothing but the object store.
    pub(crate) fn snapshot_tree(&self) -> Result<String> {
        let dir = tempfile::Builder::new()
            .prefix("agentcode-index-")
            .tempdir()
            .map_err(|e| WorkspaceError::io("creating a temporary index", e))?;
        let index = dir.path().join("index");
        let user_index = self.info.git_dir.join("index");
        if user_index.is_file() && copy_index(&user_index, &index).is_ok() {
            match self.snapshot_into(&index, true) {
                Ok(tree) => return Ok(tree),
                // A sparse checkout's snapshot is only safe from the copy.
                Err(e @ WorkspaceError::SparseCheckout(_)) => return Err(e),
                Err(_) => {
                    // The copy may carry extensions this path cannot use;
                    // start again from HEAD.
                    let _ = std::fs::remove_file(&index);
                }
            }
        }
        self.snapshot_into(&index, false)
    }

    /// True when the working tree is a sparse checkout.
    fn is_sparse(&self) -> Result<bool> {
        let value = self
            .top_cmd()
            .no_filters()
            .args(["config", "--type=bool", "--get", "core.sparseCheckout"])
            .probe()?;
        Ok(value.as_deref() == Some("true"))
    }

    pub(crate) fn snapshot_cmd(&self, index: &Path) -> Git<'a> {
        self.top_cmd().index(index).args([
            "-c",
            "core.splitIndex=false",
            "-c",
            "advice.sparseIndexExpanded=false",
            // Never trust stat data more than git does by default.
            "-c",
            "core.trustctime=true",
            "-c",
            "core.checkStat=default",
            "-c",
            "core.ignoreStat=false",
            "-c",
            "core.untrackedCache=false",
        ])
    }

    pub(crate) fn snapshot_into(&self, index: &Path, copied: bool) -> Result<String> {
        let base = || self.snapshot_cmd(index);
        if !copied {
            if self.is_sparse()? {
                return Err(WorkspaceError::SparseCheckout(
                    "the repository's index could not be used, and a snapshot built from \
                     HEAD would record every file outside the sparse checkout as deleted"
                        .to_owned(),
                ));
            }
            if let Some(head) = self.head_commit()? {
                base().args(["read-tree", &head]).output()?;
            }
        }
        let listing = base()
            .no_filters()
            .args(["ls-files", "-s", "-v", "-z"])
            .output()?;
        let entries = parse_listing(&listing);
        let mut kept = BTreeSet::new();
        if copied {
            // Clear assume-unchanged so edits are visible to `add -A`. Entries
            // outside the sparse cone must survive even when absent on disk.
            let mut hidden = Vec::new();
            for e in &entries {
                if e.tag.eq_ignore_ascii_case(&b's') {
                    kept.insert(e.path.to_vec());
                }
                if e.tag.is_ascii_lowercase() {
                    hidden.extend_from_slice(e.path);
                    hidden.push(0);
                }
            }
            if !hidden.is_empty() {
                base()
                    .args(["update-index", "--no-assume-unchanged", "-z", "--stdin"])
                    .stdin(hidden)
                    .output()?;
            }
            self.restat_filtered(index, &entries, &kept)?;
        }
        // Keeps `add -A` from running `git status` inside submodules; see
        // `gitlink.rs`.
        // Neither clearing assume-unchanged nor restatting filtered files
        // changes a gitlink's id, stage or skip-worktree bit. Reuse the listing.
        let masked = self.mask_gitlinks(index, &entries)?;
        drop(entries);
        drop(listing);
        base().args(["add", "-A", "--", ":/"]).output()?;
        self.unmask_gitlinks(index, &masked)?;
        if !kept.is_empty() {
            self.check_kept(index, &kept)?;
        }
        Ok(base().arg("write-tree").text()?)
    }

    /// Drops the stat data of every entry of the copied index whose `filter`
    /// attribute names a configured driver, so `add -A` hashes the file as
    /// it is on disk (see the module documentation). Skip-worktree entries
    /// (not on disk), unmerged stages and submodules are left alone.
    fn restat_filtered(
        &self,
        index: &Path,
        entries: &[IndexEntry<'_>],
        kept: &BTreeSet<Vec<u8>>,
    ) -> Result<()> {
        let drivers = Git::filter_drivers(self.git, &self.info.toplevel)?;
        if drivers.is_empty() {
            return Ok(());
        }
        let candidates: Vec<&IndexEntry<'_>> = entries
            .iter()
            .filter(|e| e.stage == "0" && e.mode != "160000" && !kept.contains(e.path))
            .collect();
        if candidates.is_empty() {
            return Ok(());
        }
        let mut paths = Vec::new();
        for e in &candidates {
            paths.extend_from_slice(e.path);
            paths.push(0);
        }
        let attrs = self
            .snapshot_cmd(index)
            .args(["check-attr", "-z", "--stdin", "filter"])
            .stdin(paths)
            .output()?;
        // Records of three fields: path, attribute, value.
        let fields: Vec<&[u8]> = attrs.split(|b| *b == 0).collect();
        let filtered: BTreeSet<&[u8]> = fields
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|[_, _, value]| drivers.iter().any(|d| d.as_slice() == *value))
            .map(|[path, _, _]| *path)
            .collect();
        let mut info = Vec::new();
        for e in candidates.iter().filter(|e| filtered.contains(e.path)) {
            info.extend_from_slice(format!("{} {}\t", e.mode, e.oid).as_bytes());
            info.extend_from_slice(e.path);
            info.push(0);
        }
        if !info.is_empty() {
            self.snapshot_cmd(index)
                .args(["update-index", "-z", "--index-info"])
                .stdin(info)
                .output()?;
        }
        Ok(())
    }

    /// Fails unless every skip-worktree entry is still in the index.
    fn check_kept(&self, index: &Path, kept: &BTreeSet<Vec<u8>>) -> Result<()> {
        let listing = self.snapshot_cmd(index).args(["ls-files", "-z"]).output()?;
        let present: BTreeSet<&[u8]> = listing.split(|b| *b == 0).collect();
        if let Some(lost) = kept.iter().find(|p| !present.contains(p.as_slice())) {
            return Err(WorkspaceError::SparseCheckout(format!(
                "the snapshot would record `{}`, outside the sparse checkout, as deleted",
                String::from_utf8_lossy(lost)
            )));
        }
        Ok(())
    }
}

/// One record of `ls-files -s -v -z`: `<tag> <mode> <id> <stage>\t<path>`.
pub(crate) struct IndexEntry<'b> {
    pub(crate) tag: u8,
    pub(crate) mode: &'b str,
    pub(crate) oid: &'b str,
    pub(crate) stage: &'b str,
    pub(crate) path: &'b [u8],
}

pub(crate) fn parse_listing(listing: &[u8]) -> Vec<IndexEntry<'_>> {
    let mut entries = Vec::new();
    for rec in listing.split(|b| *b == 0) {
        let Some(tab) = rec.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let (Some(&tag), Ok(head)) = (rec.first(), std::str::from_utf8(&rec[..tab])) else {
            continue;
        };
        let mut f = head.split(' ').skip(1);
        if let (Some(mode), Some(oid), Some(stage)) = (f.next(), f.next(), f.next()) {
            entries.push(IndexEntry {
                tag,
                mode,
                oid,
                stage,
                path: &rec[tab + 1..],
            });
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::GitConfig;

    #[test]
    fn parses_the_index_listing() {
        let l = b"H 100644 aaaa 0\tsp ace\0s 100644 bbbb 0\tdir/x\0";
        let e = parse_listing(l);
        assert_eq!(e.len(), 2);
        assert_eq!(
            (e[0].tag, e[0].mode, e[0].oid, e[0].stage),
            (b'H', "100644", "aaaa", "0")
        );
        assert_eq!(e[0].path, b"sp ace");
        assert_eq!((e[1].tag, e[1].path), (b's', &b"dir/x"[..]));
    }
    use crate::repo::{Discovery, discover};
    use std::time::SystemTime;

    fn isolated(dir: &Path) -> GitConfig {
        let cfg = dir.join("gitconfig");
        std::fs::write(&cfg, "").unwrap();
        GitConfig {
            program: "git".into(),
            env: vec![
                ("GIT_CONFIG_GLOBAL".into(), cfg.into_os_string()),
                ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
                ("GIT_AUTHOR_NAME".into(), "T".into()),
                ("GIT_AUTHOR_EMAIL".into(), "t@example.invalid".into()),
                ("GIT_COMMITTER_NAME".into(), "T".into()),
                ("GIT_COMMITTER_EMAIL".into(), "t@example.invalid".into()),
            ],
        }
    }

    struct Fixture {
        tmp: tempfile::TempDir,
        root: std::path::PathBuf,
        git: GitConfig,
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("r");
            std::fs::create_dir(&root).unwrap();
            let git = isolated(tmp.path());
            let f = Self { tmp, root, git };
            f.run(&["init", "-q", "-b", "main"]);
            f
        }

        fn run(&self, args: &[&str]) -> Vec<u8> {
            Git::new(&self.git, &self.root).args(args).output().unwrap()
        }

        fn tree_files(&self, tree: &str) -> String {
            String::from_utf8(self.run(&["ls-tree", "-r", "--name-only", tree])).unwrap()
        }

        fn with_repo<T>(&self, f: impl FnOnce(&Repo<'_>) -> T) -> T {
            let Discovery::Repo(info) = discover(&self.git, &self.root) else {
                panic!("not a repository");
            };
            f(&Repo {
                git: &self.git,
                info: &info,
                root: &self.root,
            })
        }

        fn copy_index(&self, name: &str) -> std::path::PathBuf {
            let index = self.tmp.path().join(name);
            copy_index(&self.root.join(".git/index"), &index).unwrap();
            index
        }
    }

    /// The copy of the index is dated before the original, so git's racy
    /// check covers every entry recorded near the time the index was written;
    /// a time near the epoch never reaches zero, which would switch the check
    /// off.
    #[test]
    fn the_copied_index_is_dated_before_the_original() {
        let tmp = tempfile::tempdir().unwrap();
        let (user, copy) = (tmp.path().join("index"), tmp.path().join("copy"));
        let mtime = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        std::fs::write(&user, b"DIRC").unwrap();
        copy_index(&user, &copy).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"DIRC");
        assert_eq!(mtime(&copy), mtime(&user) - RACY_MARGIN);

        let old = UNIX_EPOCH + Duration::from_secs(2);
        std::fs::File::options()
            .write(true)
            .open(&user)
            .unwrap()
            .set_modified(old)
            .unwrap();
        copy_index(&user, &copy).unwrap();
        assert_eq!(mtime(&copy), UNIX_EPOCH + EARLIEST_INDEX_TIME);
        assert!(SystemTime::now() > mtime(&copy));
    }

    /// The fast path (a copy of the user's index) works on its own, and
    /// clears assume-unchanged so edits behind it are captured.
    #[test]
    fn snapshot_from_a_copied_index() {
        let f = Fixture::new();
        std::fs::write(f.root.join("a"), "a\n").unwrap();
        f.run(&["add", "a"]);
        f.run(&["commit", "-q", "-m", "i"]);
        f.run(&["update-index", "--assume-unchanged", "a"]);
        std::fs::write(f.root.join("a"), "b\n").unwrap();
        std::fs::write(f.root.join("u"), "u\n").unwrap();
        let index = f.copy_index("index-copy");
        let tree = f.with_repo(|r| r.snapshot_into(&index, true)).unwrap();
        let blob = |p: &str| {
            Git::new(&f.git, &f.root)
                .args(["cat-file", "blob", &format!("{tree}:{p}")])
                .text()
                .unwrap()
        };
        assert_eq!(blob("a"), "b");
        assert_eq!(blob("u"), "u");
    }

    /// In a sparse checkout the copied index keeps files outside the cone,
    /// with and without a sparse index, and the path from `HEAD` refuses.
    #[test]
    fn sparse_checkouts_never_lose_files_outside_the_cone() {
        let f = Fixture::new();
        std::fs::create_dir_all(f.root.join("in")).unwrap();
        std::fs::create_dir_all(f.root.join("out/deep")).unwrap();
        std::fs::write(f.root.join("in/a"), "a\n").unwrap();
        std::fs::write(f.root.join("out/deep/b"), "b\n").unwrap();
        std::fs::write(f.root.join("top"), "t\n").unwrap();
        f.run(&["add", "-A"]);
        f.run(&["commit", "-q", "-m", "i"]);
        f.run(&["sparse-checkout", "set", "--cone", "in"]);
        assert!(!f.root.join("out/deep/b").exists());
        std::fs::write(f.root.join("in/new"), "n\n").unwrap();
        for sparse_index in ["false", "true"] {
            f.run(&["config", "index.sparse", sparse_index]);
            f.run(&["sparse-checkout", "reapply"]);
            let index = f.copy_index(&format!("index-{sparse_index}"));
            let tree = f.with_repo(|r| r.snapshot_into(&index, true)).unwrap();
            assert_eq!(f.tree_files(&tree), "in/a\nin/new\nout/deep/b\ntop\n");
            let tree = f.with_repo(|r| r.snapshot_tree()).unwrap();
            assert_eq!(f.tree_files(&tree), "in/a\nin/new\nout/deep/b\ntop\n");
        }
        let fresh = f.tmp.path().join("fresh-index");
        let err = f.with_repo(|r| r.snapshot_into(&fresh, false)).unwrap_err();
        assert!(matches!(err, WorkspaceError::SparseCheckout(_)), "{err:?}");
        assert!(err.to_string().contains("sparse"), "{err}");
    }
}
