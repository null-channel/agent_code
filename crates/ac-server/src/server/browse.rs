//! `project/browse`: the child directories of a directory being typed, and
//! what `~` means in a path a person types (`project/add` too).
//!
//! It reads directory names anywhere on the server's machine, so its work
//! is bounded (see [`crate::Limits`]):
//!
//! - the read runs on a blocking thread, never on the async threads;
//! - one call examines at most `browse_entries` directory entries, matching
//!   or not; past that it stops and answers `truncated`;
//! - one call takes at most `browse_timeout`, waiting for its turn
//!   included; a slower one (a hung network mount) answers with no entries
//!   and `truncated`, and its thread finishes the read in the background;
//! - at most `browse_concurrent` reads run at once. A read that outlived
//!   its call keeps its place until it returns, so hung reads hold places
//!   rather than piling up threads, and later calls run out of time
//!   waiting instead.
//!
//! Nothing is canonicalised (`project/add` does not either): the directory
//! listed is the one typed, with `~` expanded.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ac_protocol::ErrorObject;
use ac_protocol::methods::{DirectoryEntry, ProjectBrowseParams, ProjectBrowseResult};
use tokio::sync::Semaphore;

use super::Shared;

/// Entries returned when the call gives no `limit`.
pub(crate) const DEFAULT_LIMIT: u32 = 50;
/// The most entries one call returns, whatever `limit` says.
pub(crate) const MAX_LIMIT: u32 = 200;

/// The places for concurrent reads.
pub(crate) struct BrowseGate {
    permits: Arc<Semaphore>,
}

impl BrowseGate {
    pub(crate) fn new(concurrent: usize) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(concurrent)),
        }
    }
}

/// Why a typed path could not be read as a path on the server's machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TildeError {
    /// Neither absolute nor beginning with `~`.
    Relative,
    /// `~name`: another user's home directory.
    OtherUser,
    /// `~` with no known home directory.
    NoHome,
}

impl TildeError {
    /// `invalid_params` naming the field.
    pub(crate) fn to_error(&self, field: &str, typed: &str) -> ErrorObject {
        let why = match self {
            Self::Relative => format!("`{typed}` is neither absolute nor begins with `~`"),
            Self::OtherUser => {
                format!("`{typed}`: only `~` or `~/` (the server's user) is supported, not `~name`")
            }
            Self::NoHome => format!("`{typed}`: the server's home directory is not known"),
        };
        ErrorObject::invalid_param(field, why)
    }
}

/// `typed` with a leading `~` (alone or followed by `/`) replaced by
/// `home`. An absolute path is returned as it is; anything else is an
/// error.
pub(crate) fn expand_tilde(typed: &str, home: Option<&str>) -> Result<String, TildeError> {
    if typed.starts_with('/') {
        return Ok(typed.to_owned());
    }
    let Some(rest) = typed.strip_prefix('~') else {
        return Err(TildeError::Relative);
    };
    if !(rest.is_empty() || rest.starts_with('/')) {
        return Err(TildeError::OtherUser);
    }
    let home = home.ok_or(TildeError::NoHome)?;
    let home = home.trim_end_matches('/');
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    Ok(format!("{home}/{rest}"))
}

/// The directory to list (absolute, ending in `/`) and the beginning of a
/// name, from what was typed.
pub(crate) fn split_typed(typed: &str, home: Option<&str>) -> Result<(String, String), TildeError> {
    let typed = match typed {
        "" | "~" => "~/",
        t => t,
    };
    let full = expand_tilde(typed, home)?;
    // `full` is absolute, so it holds a `/`.
    let at = full.rfind('/').map_or(0, |i| i + 1);
    let (dir, prefix) = full.split_at(at);
    Ok((dir.to_owned(), prefix.to_owned()))
}

/// What one listing found.
#[derive(Debug, Default)]
pub(crate) struct Listing {
    pub entries: Vec<DirectoryEntry>,
    pub truncated: bool,
}

/// Lists `dir`'s child directories whose names begin with `prefix` (see
/// [`ProjectBrowseParams::path`] for the rules), examining at most
/// `examine` entries. Blocking.
pub(crate) fn list(dir: &str, prefix: &str, limit: usize, examine: usize) -> Listing {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Listing::default();
    };
    let exact = prefix.chars().any(char::is_uppercase);
    let want = if exact {
        prefix.to_owned()
    } else {
        prefix.to_lowercase()
    };
    let hidden = prefix.starts_with('.');
    let mut names = Vec::new();
    let mut capped = false;
    for (seen, entry) in read.enumerate() {
        if seen >= examine {
            capped = true;
            break;
        }
        let Ok(entry) = entry else { continue };
        // A name that is not UTF-8 cannot be typed or returned.
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') && !hidden {
            continue;
        }
        let matches = if exact {
            name.starts_with(&want)
        } else {
            name.to_lowercase().starts_with(&want)
        };
        if !matches {
            continue;
        }
        let is_dir = match entry.file_type() {
            Ok(t) if t.is_dir() => true,
            // A link counts when it leads to a directory; a broken one not.
            Ok(t) if t.is_symlink() => std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir()),
            _ => false,
        };
        if is_dir {
            names.push(name);
        }
    }
    names.sort();
    let truncated = capped || names.len() > limit;
    names.truncate(limit);
    let entries = names
        .into_iter()
        .map(|name| {
            let path = format!("{dir}{name}");
            let git = std::fs::symlink_metadata(Path::new(&path).join(".git")).is_ok();
            DirectoryEntry { name, path, git }
        })
        .collect();
    Listing { entries, truncated }
}

/// `project/browse`.
pub(crate) async fn browse(
    shared: &Arc<Shared>,
    p: ProjectBrowseParams,
) -> Result<ProjectBrowseResult, ErrorObject> {
    let (directory, prefix) = split_typed(&p.path, shared.config.home_dir.as_deref())
        .map_err(|e| e.to_error("path", &p.path))?;
    let limit = p.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT) as usize;
    let limits = &shared.config.limits;
    let listing = bounded(
        &shared.browse.permits,
        limits.browse_timeout,
        directory.clone(),
        prefix,
        limit,
        limits.browse_entries,
    )
    .await;
    Ok(ProjectBrowseResult {
        directory,
        entries: listing.entries,
        truncated: listing.truncated,
    })
}

/// [`list`] on a blocking thread, holding a place, within `timeout`.
async fn bounded(
    permits: &Arc<Semaphore>,
    timeout: Duration,
    dir: String,
    prefix: String,
    limit: usize,
    examine: usize,
) -> Listing {
    let incomplete = Listing {
        entries: Vec::new(),
        truncated: true,
    };
    let deadline = tokio::time::Instant::now() + timeout;
    let permit = match tokio::time::timeout_at(deadline, permits.clone().acquire_owned()).await {
        Ok(Ok(p)) => p,
        _ => {
            tracing::warn!("project/browse: no free place to read a directory in time");
            return incomplete;
        }
    };
    let read = tokio::task::spawn_blocking(move || {
        // Held until the read returns, even after the call gave up on it.
        let _permit = permit;
        list(&dir, &prefix, limit, examine)
    });
    match tokio::time::timeout_at(deadline, read).await {
        Ok(Ok(listing)) => listing,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "project/browse: the directory read failed");
            incomplete
        }
        Err(_) => {
            tracing::warn!("project/browse: reading a directory took too long");
            incomplete
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_and_splitting() {
        let home = Some("/home/u/");
        assert_eq!(
            split_typed("", home).unwrap(),
            ("/home/u/".into(), String::new())
        );
        assert_eq!(
            split_typed("~", home).unwrap(),
            ("/home/u/".into(), String::new())
        );
        assert_eq!(
            split_typed("~/code/ag", home).unwrap(),
            ("/home/u/code/".into(), "ag".into())
        );
        assert_eq!(
            split_typed("/srv/", None).unwrap(),
            ("/srv/".into(), String::new())
        );
        assert_eq!(split_typed("/", None).unwrap(), ("/".into(), String::new()));
        assert_eq!(split_typed("srv/", home), Err(TildeError::Relative));
        assert_eq!(split_typed("~bob/x", home), Err(TildeError::OtherUser));
        assert_eq!(split_typed("~/x", None), Err(TildeError::NoHome));
        assert_eq!(expand_tilde("~", Some("/")).unwrap(), "/");
        assert_eq!(expand_tilde("~/a", Some("/h")).unwrap(), "/h/a");
        assert_eq!(expand_tilde("/a/~", Some("/h")).unwrap(), "/a/~");
    }
}
