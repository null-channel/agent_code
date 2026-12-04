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
//!   waiting instead;
//! - while such a read is still running, a call for the same directory
//!   answers at once (no entries, `truncated`) and starts no read. Typing
//!   in a directory that hangs asks for it again on every key; without
//!   this, four keys would take every place and stop browsing everywhere
//!   else until the mount answers. A hung directory holds one place.
//!
//! Nothing is canonicalised (`project/add` does not either): the directory
//! listed is the one typed, with `~` expanded.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ac_protocol::ErrorObject;
use ac_protocol::methods::{DirectoryEntry, ProjectBrowseParams, ProjectBrowseResult};
use tokio::sync::Semaphore;

use super::Shared;

/// Entries returned when the call gives no `limit`.
pub(crate) const DEFAULT_LIMIT: u32 = 50;
/// The most entries one call returns, whatever `limit` says.
pub(crate) const MAX_LIMIT: u32 = 200;

/// The places for concurrent reads, and the reads that are running.
pub(crate) struct BrowseGate {
    permits: Arc<Semaphore>,
    reads: Arc<Reads>,
}

impl BrowseGate {
    pub(crate) fn new(concurrent: usize) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(concurrent)),
            reads: Arc::default(),
        }
    }
}

/// The reads that are running.
#[derive(Default)]
struct Reads {
    state: Mutex<ReadsState>,
}

#[derive(Default)]
struct ReadsState {
    next: u64,
    running: Vec<Running>,
}

/// One running read.
struct Running {
    id: u64,
    dir: String,
    /// Its call ran out of time and answered without it.
    abandoned: bool,
}

impl Reads {
    fn state(&self) -> MutexGuard<'_, ReadsState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes a read of `dir` as running until the returned value is
    /// dropped.
    fn begin(self: &Arc<Self>, dir: &str) -> ReadInProgress {
        let mut st = self.state();
        let id = st.next;
        st.next += 1;
        st.running.push(Running {
            id,
            dir: dir.to_owned(),
            abandoned: false,
        });
        ReadInProgress {
            id,
            reads: Arc::clone(self),
        }
    }

    /// The call that started read `id` gave up on it. Nothing to note when
    /// the read has just returned.
    fn abandon(&self, id: u64) {
        if let Some(r) = self.state().running.iter_mut().find(|r| r.id == id) {
            r.abandoned = true;
        }
    }

    /// Whether a read of `dir` that its call gave up on is still running.
    fn hung(&self, dir: &str) -> bool {
        self.state()
            .running
            .iter()
            .any(|r| r.abandoned && r.dir == dir)
    }
}

/// A running read; dropping it (the read returned, or panicked) takes it
/// off the list.
struct ReadInProgress {
    id: u64,
    reads: Arc<Reads>,
}

impl Drop for ReadInProgress {
    fn drop(&mut self) {
        self.reads.state().running.retain(|r| r.id != self.id);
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
    let examine = limits.browse_entries;
    let dir = directory.clone();
    let listing = bounded(
        &shared.browse,
        limits.browse_timeout,
        &directory,
        move || list(&dir, &prefix, limit, examine),
    )
    .await;
    Ok(ProjectBrowseResult {
        directory,
        entries: listing.entries,
        truncated: listing.truncated,
    })
}

/// `read` (a [`list`] of `dir`) on a blocking thread, holding a place,
/// within `timeout`.
async fn bounded(
    gate: &BrowseGate,
    timeout: Duration,
    dir: &str,
    read: impl FnOnce() -> Listing + Send + 'static,
) -> Listing {
    let incomplete = Listing {
        entries: Vec::new(),
        truncated: true,
    };
    if gate.reads.hung(dir) {
        tracing::debug!("project/browse: an earlier read of this directory is still running");
        return incomplete;
    }
    let deadline = tokio::time::Instant::now() + timeout;
    let permit = match tokio::time::timeout_at(deadline, gate.permits.clone().acquire_owned()).await
    {
        Ok(Ok(p)) => p,
        _ => {
            tracing::warn!("project/browse: no free place to read a directory in time");
            return incomplete;
        }
    };
    let running = gate.reads.begin(dir);
    let id = running.id;
    let task = tokio::task::spawn_blocking(move || {
        // Both held until the read returns, even after the call gave up on
        // it.
        let _permit = permit;
        let _running = running;
        read()
    });
    match tokio::time::timeout_at(deadline, task).await {
        Ok(Ok(listing)) => listing,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "project/browse: the directory read failed");
            incomplete
        }
        Err(_) => {
            gate.reads.abandon(id);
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

    fn one(name: &str) -> Listing {
        Listing {
            entries: vec![DirectoryEntry {
                name: name.to_owned(),
                path: format!("/x/{name}"),
                git: false,
            }],
            truncated: false,
        }
    }

    /// A read that outlives its call: the call answers in time, the read
    /// keeps one place, and later calls for that directory start no read
    /// until it returns.
    #[tokio::test]
    async fn a_hung_directory_holds_one_place_and_answers_at_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc;

        let gate = BrowseGate::new(2);
        let short = Duration::from_millis(50);
        let (release, held) = mpsc::channel::<()>();
        let started = tokio::time::Instant::now();
        let hung = bounded(&gate, short, "/hung/", move || {
            let _ = held.recv();
            one("late")
        })
        .await;
        assert!(hung.entries.is_empty() && hung.truncated);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "answered in time"
        );
        assert_eq!(
            gate.permits.available_permits(),
            1,
            "the read keeps its place"
        );

        // The same directory again, as every key typed in it asks: no read.
        let reads = Arc::new(AtomicUsize::new(0));
        for _ in 0..5 {
            let reads = Arc::clone(&reads);
            let again = bounded(&gate, Duration::from_secs(30), "/hung/", move || {
                reads.fetch_add(1, Ordering::SeqCst);
                one("never")
            })
            .await;
            assert!(again.entries.is_empty() && again.truncated);
        }
        assert_eq!(reads.load(Ordering::SeqCst), 0);
        assert_eq!(
            gate.permits.available_permits(),
            1,
            "no further place taken"
        );

        // Other directories are read as usual, one with a like name too.
        for dir in ["/other/", "/hung/deeper/", "/hungry/"] {
            let l = bounded(&gate, Duration::from_secs(30), dir, || one("ok")).await;
            assert_eq!(l.entries.len(), 1, "{dir}");
        }

        // The read returns: its place is free and the directory is read again.
        release.send(()).unwrap();
        for _ in 0..500 {
            if gate.permits.available_permits() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(gate.permits.available_permits(), 2);
        assert!(!gate.reads.hung("/hung/"));
        let l = bounded(&gate, Duration::from_secs(30), "/hung/", || one("back")).await;
        assert_eq!(l.entries[0].name, "back");
        assert!(gate.reads.state().running.is_empty());
    }

    /// A read that panics leaves nothing behind.
    #[tokio::test]
    async fn a_failed_read_frees_its_place() {
        let gate = BrowseGate::new(1);
        let l = bounded(&gate, Duration::from_secs(30), "/x/", || {
            panic!("read failed")
        })
        .await;
        assert!(l.entries.is_empty() && l.truncated);
        assert_eq!(gate.permits.available_permits(), 1);
        assert!(gate.reads.state().running.is_empty());
        let l = bounded(&gate, Duration::from_secs(30), "/x/", || one("ok")).await;
        assert_eq!(l.entries.len(), 1);
    }
}
