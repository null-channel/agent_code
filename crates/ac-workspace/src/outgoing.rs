//! What a push would do, listed for a person to look over before it runs:
//! the files it would commit and the commits it would send
//! (`workspace/status` with `detail`). Local only, as the status is.

use std::path::Path;

use ac_protocol::Timestamp;
use ac_protocol::methods::{FileChange, WorkspaceCommit, WorkspaceFile};

use crate::branch::BranchStatus;
use crate::remote_error::RemoteError;
use crate::remote_git::{Reach, RemoteGit};

/// The most files listed.
pub const MAX_OUTGOING_FILES: usize = 200;
/// The most commits listed.
pub const MAX_OUTGOING_COMMITS: usize = 50;

/// What a push of a working directory would commit and send.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outgoing {
    /// The files it would commit, at most [`MAX_OUTGOING_FILES`].
    pub files: Vec<WorkspaceFile>,
    /// The commits it would send, newest first, at most
    /// [`MAX_OUTGOING_COMMITS`].
    pub commits: Vec<WorkspaceCommit>,
    /// How many commits it would send.
    pub unpushed: u32,
}

/// What `git status --porcelain` says about a file, as one change. `XY`
/// are the index's and the working tree's letters.
fn change_of(x: char, y: char) -> FileChange {
    match (x, y) {
        ('?', _) => FileChange::Added,
        ('D', _) | (_, 'D') => FileChange::Deleted,
        ('A', _) => FileChange::Added,
        _ => FileChange::Modified,
    }
}

/// The entries of `git status --porcelain -z --no-renames` (`XY path`,
/// each ended by a NUL), sorted by path.
fn files_of(porcelain: &str) -> Vec<WorkspaceFile> {
    let mut files: Vec<WorkspaceFile> = porcelain
        .split('\0')
        .filter_map(|entry| {
            let mut chars = entry.chars();
            let (x, y) = (chars.next()?, chars.next()?);
            let path = chars.as_str().strip_prefix(' ')?;
            (!path.is_empty()).then(|| WorkspaceFile {
                path: path.to_owned(),
                change: change_of(x, y),
            })
        })
        .collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files.truncate(MAX_OUTGOING_FILES);
    files
}

/// The fields of one commit in [`LOG_FORMAT`].
const FIELD: char = '\u{1f}';
/// Hash, author, the author's time in seconds, subject.
const LOG_FORMAT: &str = "--format=%H%x1f%an%x1f%at%x1f%s";

fn commits_of(log: &str) -> Vec<WorkspaceCommit> {
    log.split('\0')
        .filter_map(|entry| {
            let mut fields = entry.trim_start_matches('\n').splitn(4, FIELD);
            let id = fields.next().filter(|h| !h.is_empty())?;
            let author = fields.next()?;
            let seconds: i64 = fields.next()?.trim().parse().ok()?;
            let subject = fields.next()?;
            Some(WorkspaceCommit {
                id: id.to_owned(),
                subject: subject.to_owned(),
                author: author.to_owned(),
                at: Timestamp::from_unix_millis(seconds.checked_mul(1000)?)?,
            })
        })
        .collect()
}

impl RemoteGit {
    /// What a push of `dir` would commit and send, given its status `st`.
    pub fn outgoing(&self, dir: &Path, st: &BranchStatus) -> Result<Outgoing, RemoteError> {
        let range = st
            .branch
            .as_ref()
            .filter(|_| st.published)
            .map(|b| format!("refs/remotes/origin/{b}..HEAD"));
        let count = if st.published {
            st.ahead.unwrap_or(0)
        } else {
            st.unpushed
        };
        self.list_outgoing(dir, st, count, range.as_deref())
    }

    /// A manual worktree push sends commits missing from main, even if a
    /// pull request or automatic push already published the session branch.
    /// Keep the cheap count available to the Push button without a log.
    pub fn outgoing_to_main(
        &self,
        dir: &Path,
        st: &BranchStatus,
        detail: bool,
    ) -> Result<Outgoing, RemoteError> {
        const RANGE: &str = "refs/remotes/origin/main..HEAD";
        if !st.git {
            return Ok(Outgoing::default());
        }
        // Before the first fetch of main, use the ordinary local estimate.
        let count = self
            .git_probe(dir, &["rev-list", "--count", RANGE, "--"])?
            .and_then(|s| s.parse().ok());
        let unpushed = count.unwrap_or(st.unpushed);
        if !detail {
            return Ok(Outgoing {
                unpushed,
                ..Outgoing::default()
            });
        }
        self.list_outgoing(dir, st, unpushed, count.map(|_| RANGE))
    }

    fn list_outgoing(
        &self,
        dir: &Path,
        st: &BranchStatus,
        unpushed: u32,
        range: Option<&str>,
    ) -> Result<Outgoing, RemoteError> {
        if !st.git {
            return Ok(Outgoing::default());
        }
        let mut out = Outgoing {
            unpushed,
            ..Outgoing::default()
        };
        if st.changed > 0 {
            let porcelain = self.git(
                dir,
                &[
                    "status",
                    "--porcelain",
                    "-z",
                    "--untracked-files=all",
                    "--no-renames",
                    "--ignore-submodules=dirty",
                ],
                self.limits.push,
                Reach::Local,
            )?;
            out.files = files_of(&porcelain);
        }
        if out.unpushed > 0 {
            let count = format!("--max-count={MAX_OUTGOING_COMMITS}");
            let mut args = vec![
                "log",
                "-z",
                "--no-color",
                "--no-show-signature",
                count.as_str(),
                LOG_FORMAT,
            ];
            match range {
                Some(range) => args.push(range),
                None => args.extend(["HEAD", "--not", "--remotes=origin"]),
            }
            let log = self.git(dir, &args, self.limits.push, Reach::Local)?;
            out.commits = commits_of(&log);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_entries_are_read_with_their_letters() {
        let files = files_of(" M a b.txt\0?? new/x.rs\0D  gone\0A  added\0AD both\0UU clash\0");
        let got: Vec<(&str, &str)> = files
            .iter()
            .map(|f| (f.path.as_str(), f.change.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("a b.txt", "modified"),
                ("added", "added"),
                ("both", "deleted"),
                ("clash", "modified"),
                ("gone", "deleted"),
                ("new/x.rs", "added"),
            ]
        );
    }

    #[test]
    fn log_entries_keep_a_subject_with_the_separator_in_it() {
        let log = "abc\u{1f}Ann Lee\u{1f}1700000000\u{1f}Fix \u{1f} it\0def\u{1f}B\u{1f}x\u{1f}bad time\0";
        let commits = commits_of(log);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].id, "abc");
        assert_eq!(commits[0].author, "Ann Lee");
        assert_eq!(commits[0].subject, "Fix \u{1f} it");
        assert_eq!(commits[0].at.to_string(), "2023-11-14T22:13:20.000Z");
    }
}
