//! `fs/search`: fuzzy file names and literal content, with smart case (a
//! query with an upper-case letter is case-sensitive) and a result cap.

use std::io::Read;
use std::path::Path;

use ac_protocol::methods::{FsMatch, FsSearchResult};
use regex::bytes::RegexBuilder;

use crate::error::{Result, WorkspaceError};
use crate::fs::{FsLimits, walker};

fn smart_case_sensitive(query: &str) -> bool {
    query.chars().any(char::is_uppercase)
}

/// The effective limit.
pub(crate) fn clamp_limit(limit: Option<u32>, limits: &FsLimits) -> usize {
    let l = limit.unwrap_or(limits.search_default_limit);
    l.clamp(1, limits.search_max_limit.max(1)) as usize
}

/// Every non-ignored file and symlink under `root`, as `/`-separated paths
/// relative to it, in path order.
fn files(root: &Path, limits: &FsLimits) -> Vec<(String, std::path::PathBuf, bool)> {
    let mut out = Vec::new();
    for entry in walker(root, limits)
        .sort_by_file_path(|a, b| a.cmp(b))
        .build()
        .flatten()
    {
        let Some(ft) = entry.file_type() else {
            continue;
        };
        if !(ft.is_file() || ft.is_symlink()) {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        out.push((rel, entry.path().to_path_buf(), ft.is_file()));
    }
    out
}

/// Scores `query` as a subsequence of `candidate`; `None` when it is not one.
/// Higher is better: consecutive matches, matches at word starts and
/// matches in the file name score more.
fn fuzzy_score(query: &[char], candidate: &str, case_sensitive: bool) -> Option<i64> {
    let cand: Vec<char> = candidate.chars().collect();
    let name_start = candidate
        .rfind('/')
        .map_or(0, |i| candidate[..=i].chars().count());
    let eq = |a: char, b: char| {
        if case_sensitive {
            a == b
        } else {
            a.to_lowercase().eq(b.to_lowercase())
        }
    };
    let mut score: i64 = 0;
    let mut ci = 0;
    let mut prev: Option<usize> = None;
    for &q in query {
        let pos = (ci..cand.len()).find(|&i| eq(q, cand[i]))?;
        score += 1;
        if prev.is_some_and(|p| p + 1 == pos) {
            score += 5;
        }
        let at_boundary = pos == 0
            || matches!(cand[pos - 1], '/' | '_' | '-' | '.' | ' ')
            || (cand[pos].is_uppercase() && cand[pos - 1].is_lowercase());
        if at_boundary {
            score += 3;
        }
        if pos >= name_start {
            score += 2;
        }
        prev = Some(pos);
        ci = pos + 1;
    }
    Some(score * 16 - cand.len() as i64)
}

pub(crate) fn search_files(
    root: &Path,
    query: &str,
    limit: Option<u32>,
    limits: &FsLimits,
) -> FsSearchResult {
    let limit = clamp_limit(limit, limits);
    let sensitive = smart_case_sensitive(query);
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    let mut scored: Vec<(i64, String)> = files(root, limits)
        .into_iter()
        .filter_map(|(rel, _, _)| fuzzy_score(&q, &rel, sensitive).map(|s| (s, rel)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let truncated = scored.len() > limit;
    scored.truncate(limit);
    FsSearchResult {
        matches: scored
            .into_iter()
            .map(|(_, path)| FsMatch {
                path,
                line: None,
                text: None,
            })
            .collect(),
        truncated,
    }
}

pub(crate) fn search_content(
    root: &Path,
    query: &str,
    limit: Option<u32>,
    limits: &FsLimits,
) -> Result<FsSearchResult> {
    if query.is_empty() {
        return Err(WorkspaceError::param("query", "the query is empty"));
    }
    if query.contains('\n') {
        return Err(WorkspaceError::param(
            "query",
            "a content query matches within one line",
        ));
    }
    let limit = clamp_limit(limit, limits);
    let re = RegexBuilder::new(&regex::escape(query))
        .case_insensitive(!smart_case_sensitive(query))
        .unicode(true)
        .build()
        .map_err(|e| WorkspaceError::param("query", e.to_string()))?;
    let mut matches = Vec::new();
    let mut truncated = false;
    'files: for (rel, full, is_file) in files(root, limits) {
        if !is_file {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&full) else {
            continue;
        };
        if meta.len() > limits.search_max_file_bytes {
            continue;
        }
        let mut data = Vec::new();
        let Ok(file) = std::fs::File::open(&full) else {
            continue;
        };
        if file
            .take(limits.search_max_file_bytes)
            .read_to_end(&mut data)
            .is_err()
        {
            continue;
        }
        if data[..data.len().min(8000)].contains(&0) {
            continue;
        }
        for (i, line) in data.split(|b| *b == b'\n').enumerate() {
            if !re.is_match(line) {
                continue;
            }
            if matches.len() == limit {
                truncated = true;
                break 'files;
            }
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            let text: String = String::from_utf8_lossy(line)
                .chars()
                .take(limits.search_max_line_chars)
                .collect();
            matches.push(FsMatch {
                path: rel.clone(),
                line: Some(u32::try_from(i + 1).unwrap_or(u32::MAX)),
                text: Some(text),
            });
        }
    }
    Ok(FsSearchResult { matches, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(q: &str, c: &str) -> Option<i64> {
        let q: Vec<char> = q.chars().collect();
        fuzzy_score(&q, c, smart_case_sensitive(&q.iter().collect::<String>()))
    }

    #[test]
    fn fuzzy_prefers_names_and_runs() {
        assert!(score("main", "src/main.rs") > score("main", "m/a/i/n.rs"));
        assert!(score("lib", "src/lib.rs") > score("lib", "lib/other/thing.rs"));
        assert!(score("xyz", "src/main.rs").is_none());
        assert!(score("Main", "src/main.rs").is_none());
        assert!(score("main", "src/Main.rs").is_some());
    }
}
