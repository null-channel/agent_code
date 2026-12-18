//! Diffs between two trees with `git diff-tree`, a plumbing command that
//! ignores the user's porcelain diff settings (external diff tools, prefixes,
//! colour). Every call also says `--no-ext-diff --no-textconv`, so no diff
//! driver a repository's attributes name can run a program. The two trees
//! are object ids this crate obtained from git, and paths always follow
//! `--` and are taken literally (`--literal-pathspecs`).

use ac_protocol::methods::{FileChange, FileDiff};
use ac_protocol::model::Changes;

use crate::checkpoint::Repo;
use crate::error::{GitError, Result};
use crate::git::Git;

/// One entry of `--raw` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawEntry {
    pub(crate) old_mode: String,
    pub(crate) new_mode: String,
    pub(crate) status: u8,
    /// The path before (for a rename), or the only path.
    pub(crate) src: String,
    /// The path after a rename. `None` otherwise.
    pub(crate) dst: Option<String>,
}

impl RawEntry {
    pub(crate) fn path(&self) -> &str {
        self.dst.as_deref().unwrap_or(&self.src)
    }
}

/// One entry of `--numstat` output. `None` counts mean binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NumStat {
    added: Option<u32>,
    removed: Option<u32>,
}

/// Options shared by every diff-tree call.
fn diff_tree<'a>(repo: &Repo<'a>, renames: bool) -> Git<'a> {
    repo.cmd()
        .args([
            "--literal-pathspecs",
            "diff-tree",
            "-r",
            "--relative",
            "--no-ext-diff",
            "--no-textconv",
        ])
        .arg(if renames { "-M" } else { "--no-renames" })
}

fn with_paths<'a>(git: Git<'a>, a: &str, b: &str, paths: Option<&[String]>) -> Git<'a> {
    let git = git.args([a, b]).arg("--");
    match paths {
        Some(p) => git.args(p),
        None => git,
    }
}

/// Raw entries and numstats between two trees.
fn raw_and_numstat(
    repo: &Repo<'_>,
    a: &str,
    b: &str,
    paths: Option<&[String]>,
    renames: bool,
    numstat: bool,
) -> Result<(Vec<RawEntry>, Vec<NumStat>)> {
    // Both ids have already been resolved to trees. Distinct checkpoint
    // commits often share a tree, especially on turns with no edits.
    if a == b {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut git = diff_tree(repo, renames).args(["-z", "--raw"]);
    if numstat {
        git = git.arg("--numstat");
    }
    let out = with_paths(git, a, b, paths).output()?;
    parse_raw_numstat(&out).map_err(|detail| {
        GitError::Parse {
            command: "diff-tree --raw --numstat".to_owned(),
            detail,
        }
        .into()
    })
}

fn parse_raw_numstat(out: &[u8]) -> std::result::Result<(Vec<RawEntry>, Vec<NumStat>), String> {
    let mut tokens = out
        .split(|b| *b == 0)
        .map(|t| String::from_utf8_lossy(t).into_owned());
    let mut raw = Vec::new();
    let mut stats = Vec::new();
    let missing = || "truncated record".to_owned();
    while let Some(tok) = tokens.next() {
        if tok.is_empty() {
            continue;
        }
        if let Some(meta) = tok.strip_prefix(':') {
            let f: Vec<&str> = meta.split(' ').collect();
            let [old_mode, new_mode, _, _, status] = f.as_slice() else {
                return Err(format!("bad raw record `{tok}`"));
            };
            let status_byte = status.bytes().next().ok_or_else(missing)?;
            let src = tokens.next().ok_or_else(missing)?;
            let dst = if matches!(status_byte, b'R' | b'C') {
                Some(tokens.next().ok_or_else(missing)?)
            } else {
                None
            };
            raw.push(RawEntry {
                old_mode: (*old_mode).to_owned(),
                new_mode: (*new_mode).to_owned(),
                status: status_byte,
                src,
                dst,
            });
        } else {
            let mut f = tok.splitn(3, '\t');
            let (Some(a), Some(r), Some(path)) = (f.next(), f.next(), f.next()) else {
                return Err(format!("bad numstat record `{tok}`"));
            };
            if path.is_empty() {
                // A rename: the two paths follow as their own tokens.
                tokens.next().ok_or_else(missing)?;
                tokens.next().ok_or_else(missing)?;
            }
            stats.push(NumStat {
                added: a.parse().ok(),
                removed: r.parse().ok(),
            });
        }
    }
    Ok((raw, stats))
}

/// Splits `-p` output into one chunk per file, in order.
fn split_patch(out: &[u8]) -> Vec<String> {
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    for line in out.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b"diff --git ") || chunks.is_empty() {
            chunks.push(Vec::new());
        }
        if let Some(c) = chunks.last_mut() {
            c.extend_from_slice(line);
        }
    }
    chunks
        .into_iter()
        .filter(|c| c.starts_with(b"diff --git "))
        .map(|c| String::from_utf8_lossy(&c).into_owned())
        .collect()
}

/// The file type bits (`S_IFMT`) of an octal mode from `--raw` output.
fn mode_type(mode: &str) -> Option<u32> {
    u32::from_str_radix(mode, 8).ok().map(|m| m & 0o170_000)
}

/// True when git prints this entry's patch as two (a deletion and a
/// creation), which it does when a path changes type between file, symbolic
/// link and submodule.
fn patch_is_split(e: &RawEntry) -> bool {
    match (mode_type(&e.old_mode), mode_type(&e.new_mode)) {
        (Some(a), Some(b)) => a != 0 && b != 0 && a != b,
        _ => false,
    }
}

/// Pairs patch chunks with raw entries, joining the two chunks of a type
/// change into one. Leftover chunks are kept so the caller's count check
/// still catches a mismatch.
fn group_patches(raw: &[RawEntry], chunks: Vec<String>) -> Vec<String> {
    let mut chunks = chunks.into_iter();
    let mut out = Vec::with_capacity(raw.len());
    for e in raw {
        let Some(mut c) = chunks.next() else { break };
        if patch_is_split(e)
            && let Some(second) = chunks.next()
        {
            c.push_str(&second);
        }
        out.push(c);
    }
    out.extend(chunks);
    out
}

fn change_of(status: u8) -> FileChange {
    match status {
        b'A' => FileChange::Added,
        b'D' => FileChange::Deleted,
        b'R' => FileChange::Renamed,
        _ => FileChange::Modified,
    }
}

/// Per-file diffs from tree `a` to tree `b`.
pub(crate) fn file_diffs(
    repo: &Repo<'_>,
    a: &str,
    b: &str,
    paths: Option<&[String]>,
) -> Result<Vec<FileDiff>> {
    let (raw, stats) = raw_and_numstat(repo, a, b, paths, true, true)?;
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let patch_git =
        diff_tree(repo, true).args(["-p", "--no-color", "--src-prefix=a/", "--dst-prefix=b/"]);
    let patch = with_paths(patch_git, a, b, paths).output()?;
    let chunks = group_patches(&raw, split_patch(&patch));
    if stats.len() != raw.len() || chunks.len() != raw.len() {
        return Err(GitError::Parse {
            command: "diff-tree -p".to_owned(),
            detail: format!(
                "{} entries, {} numstats, {} patches",
                raw.len(),
                stats.len(),
                chunks.len()
            ),
        }
        .into());
    }
    let mut files: Vec<FileDiff> = raw
        .into_iter()
        .zip(stats)
        .zip(chunks)
        .map(|((r, s), unified)| {
            let binary = s.added.is_none() || s.removed.is_none();
            FileDiff {
                path: r.path().to_owned(),
                old_path: r.dst.as_ref().map(|_| r.src.clone()),
                change: change_of(r.status),
                unified: if binary { String::new() } else { unified },
                added: s.added.unwrap_or(0),
                removed: s.removed.unwrap_or(0),
                binary,
            }
        })
        .collect();
    files.sort_by(|x, y| x.path.cmp(&y.path));
    Ok(files)
}

/// Files, lines added and lines removed from tree `a` to tree `b`. A rename
/// counts as one file; a binary file counts with no lines.
pub(crate) fn changes(repo: &Repo<'_>, a: &str, b: &str) -> Result<Changes> {
    let (raw, stats) = raw_and_numstat(repo, a, b, None, true, true)?;
    Ok(Changes {
        files: raw.len() as u64,
        added: stats.iter().map(|s| u64::from(s.added.unwrap_or(0))).sum(),
        removed: stats
            .iter()
            .map(|s| u64::from(s.removed.unwrap_or(0)))
            .sum(),
    })
}

/// Raw entries without rename detection, for revert.
pub(crate) fn raw_entries(
    repo: &Repo<'_>,
    a: &str,
    b: &str,
    paths: Option<&[String]>,
) -> Result<Vec<RawEntry>> {
    Ok(raw_and_numstat(repo, a, b, paths, false, false)?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_raw_and_numstat_with_rename_and_binary() {
        let out = b":100644 100644 aaa bbb M\0src/a b.rs\0:100644 100644 ccc ddd R090\0old.txt\0new.txt\0:000000 100644 000 eee A\0bin.dat\0\
1\t2\tsrc/a b.rs\0\
3\t0\t\0old.txt\0new.txt\0\
-\t-\tbin.dat\0";
        let (raw, stats) = parse_raw_numstat(out).unwrap();
        assert_eq!(raw.len(), 3);
        assert_eq!(raw[0].src, "src/a b.rs");
        assert_eq!(raw[1].status, b'R');
        assert_eq!(raw[1].dst.as_deref(), Some("new.txt"));
        assert_eq!(raw[2].old_mode, "000000");
        assert_eq!(stats.len(), 3);
        assert_eq!(stats[1].added, Some(3));
        assert_eq!(stats[2].added, None);
    }

    #[test]
    fn splits_patch_per_file() {
        let p = b"diff --git a/x b/x\nindex 1..2\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-diff --git fake\n+y\ndiff --git a/z b/z\nnew file mode 100644\n";
        let chunks = split_patch(p);
        assert_eq!(chunks.len(), 2);
        assert!(chunks[0].contains("-diff --git fake"));
        assert!(chunks[1].starts_with("diff --git a/z"));
    }
}
