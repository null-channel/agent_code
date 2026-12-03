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

use std::collections::BTreeSet;
use std::path::Path;

use crate::checkpoint::Repo;
use crate::error::{Result, WorkspaceError};
use crate::git::Git;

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
        if user_index.is_file() && std::fs::copy(&user_index, &index).is_ok() {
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
            .args(["config", "--type=bool", "--get", "core.sparseCheckout"])
            .probe()?;
        Ok(value.as_deref() == Some("true"))
    }

    fn snapshot_cmd(&self, index: &Path) -> Git<'a> {
        self.top_cmd().index(index).args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.splitIndex=false",
            "-c",
            "advice.sparseIndexExpanded=false",
        ])
    }

    pub(crate) fn snapshot_into(&self, index: &Path, copied: bool) -> Result<String> {
        let base = || self.snapshot_cmd(index);
        let mut kept = BTreeSet::new();
        if copied {
            // Entries marked assume-unchanged would hide real edits from
            // `add -A`; clear the bit in the copy. Skip-worktree entries
            // (`S`, or `s` with assume-unchanged too) are outside a sparse
            // cone and must survive `add -A`.
            let listing = base().args(["ls-files", "-v", "-z"]).output()?;
            let mut hidden = Vec::new();
            for rec in listing.split(|b| *b == 0).filter(|r| r.len() > 2) {
                let path = &rec[2..];
                if rec[0].eq_ignore_ascii_case(&b's') {
                    kept.insert(path.to_vec());
                }
                if rec[0].is_ascii_lowercase() {
                    hidden.extend_from_slice(path);
                    hidden.push(0);
                }
            }
            if !hidden.is_empty() {
                base()
                    .args(["update-index", "--no-assume-unchanged", "-z", "--stdin"])
                    .stdin(hidden)
                    .output()?;
            }
        } else {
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
        base().args(["add", "-A", "--", ":/"]).output()?;
        if !kept.is_empty() {
            self.check_kept(index, &kept)?;
        }
        Ok(base().arg("write-tree").text()?)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::GitConfig;
    use crate::repo::{Discovery, discover};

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
            std::fs::copy(self.root.join(".git/index"), &index).unwrap();
            index
        }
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
