//! Session logs on disk: `<state>/sessions/<session id>.jsonl`.
//!
//! A log is a JSON Lines file of [`Entry`] records. The first line is a
//! [`Entry::Snapshot`] of the whole record; every later change (a message,
//! a compaction's new generation, a turn start, a rewind, a config change)
//! is one more line, so appending a message costs one short write instead
//! of rewriting the session.
//!
//! Reading replays the lines in order. A crash can leave the last line
//! cut short: a last line that does not parse is dropped (and cut off the
//! file before anything is appended after it). A bad line anywhere else is
//! an error.
//!
//! While a session is open its log holds an exclusive advisory lock on the
//! file, so a second open of the same session (from this process or
//! another) is refused instead of two sessions writing one file. The lock
//! goes with the file handle: closing the log or the process releases it.
//!
//! Sessions saved by earlier versions as one `<id>.json` document are read
//! once and carried into a new log as its snapshot.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use tokio::io::AsyncWriteExt as _;

use crate::store::{Entry, SessionRecord, write_atomic};

/// Why a session log could not be opened.
#[derive(Debug, thiserror::Error)]
pub(crate) enum OpenError {
    #[error("session `{0}` is already open")]
    Busy(String),
    #[error("no saved session `{0}`")]
    NotFound(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

fn invalid_data(message: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}

/// Replays a log. Returns the record (`None` for an empty log) and the
/// length of the part that parsed; anything after it is a cut-off last
/// line.
pub(crate) fn replay(bytes: &[u8]) -> std::io::Result<(Option<SessionRecord>, usize)> {
    let mut record: Option<SessionRecord> = None;
    let mut good = 0usize;
    let mut pos = 0usize;
    let mut line_no = 0usize;
    while pos < bytes.len() {
        let end = bytes[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |i| pos + i);
        let next = (end + 1).min(bytes.len());
        let line = &bytes[pos..end];
        line_no += 1;
        let is_last = bytes[next..].iter().all(u8::is_ascii_whitespace);
        if line.iter().all(u8::is_ascii_whitespace) {
            pos = next;
            good = next;
            continue;
        }
        let entry = match serde_json::from_slice::<Entry>(line) {
            Ok(e) => e,
            Err(_) if is_last => break,
            Err(e) => return Err(invalid_data(format!("line {line_no}: {e}"))),
        };
        match (&mut record, entry) {
            (None, Entry::Snapshot { record: r }) => record = Some(r),
            (None, _) => {
                return Err(invalid_data(
                    "the log does not start with a snapshot".to_owned(),
                ));
            }
            (Some(r), e) => r.apply(&e),
        }
        // A whole object whose newline was lost is kept; the newline is
        // written back before anything is appended.
        pos = next;
        good = next;
    }
    Ok((record, good))
}

/// An open session log, locked for this session.
#[derive(Debug)]
pub(crate) struct SessionLog {
    file: tokio::fs::File,
    /// Set after a failed write: the file may end in a partial line, which
    /// reading tolerates only as the last one, so nothing more is written.
    failed: bool,
}

impl SessionLog {
    /// Appends entries, one line each, in one write.
    pub async fn append(&mut self, entries: &[Entry]) -> std::io::Result<()> {
        if self.failed {
            return Err(std::io::Error::other(
                "an earlier write failed; the session is no longer saved",
            ));
        }
        let mut buf = Vec::new();
        for e in entries {
            serde_json::to_writer(&mut buf, e).map_err(|e| invalid_data(e.to_string()))?;
            buf.push(b'\n');
        }
        let r = async {
            self.file.write_all(&buf).await?;
            self.file.flush().await
        }
        .await;
        if r.is_err() {
            self.failed = true;
        }
        r
    }
}

/// Session logs under `<state>/sessions`.
#[derive(Debug, Clone)]
pub(crate) struct SessionStore {
    dir: PathBuf,
}

impl SessionStore {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            dir: state_dir.join("sessions"),
        }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.jsonl"))
    }

    /// Opens and locks a session's log. With `fresh`, a session without a
    /// log starts from that record; without it, a missing session is
    /// [`OpenError::NotFound`].
    pub async fn open(
        &self,
        id: &str,
        fresh: Option<SessionRecord>,
    ) -> Result<(SessionRecord, SessionLog), OpenError> {
        let dir = self.dir.clone();
        let id = id.to_owned();
        let (record, file) = tokio::task::spawn_blocking(move || open_blocking(&dir, &id, fresh))
            .await
            .map_err(|e| OpenError::Io(std::io::Error::other(e)))??;
        Ok((
            record,
            SessionLog {
                file: tokio::fs::File::from_std(file),
                failed: false,
            },
        ))
    }

    /// Writes a new session's log whole (a fork). Fails when it exists.
    pub async fn create(&self, record: &SessionRecord) -> std::io::Result<()> {
        let path = self.path(&record.id);
        if tokio::fs::try_exists(&path).await? {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("session `{}` exists", record.id),
            ));
        }
        let mut text = serde_json::to_string(&Entry::Snapshot {
            record: record.clone(),
        })
        .map_err(|e| invalid_data(e.to_string()))?;
        text.push('\n');
        write_atomic(&path, &text).await
    }
}

fn snapshot_line(record: &SessionRecord) -> std::io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(&Entry::Snapshot {
        record: record.clone(),
    })
    .map_err(|e| invalid_data(e.to_string()))?;
    line.push(b'\n');
    Ok(line)
}

fn open_blocking(
    dir: &Path,
    id: &str,
    fresh: Option<SessionRecord>,
) -> Result<(SessionRecord, std::fs::File), OpenError> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{id}.jsonl"));
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(&path)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(OpenError::Busy(id.to_owned())),
        Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let (record, good) = replay(&bytes)?;
    if good < bytes.len() {
        tracing::warn!(
            session = %id,
            "dropping {} bytes of a cut-off last line from the session log",
            bytes.len() - good
        );
        file.set_len(good as u64)?;
    }
    if let Some(record) = record {
        if good > 0 && bytes.get(good - 1) != Some(&b'\n') {
            file.write_all(b"\n")?;
        }
        return Ok((record, file));
    }
    let record = match fresh {
        Some(r) => r,
        None => match read_legacy(dir, id)? {
            Some(r) => r,
            None => {
                // Nothing to resume: leave no empty log behind.
                let _ = std::fs::remove_file(&path);
                return Err(OpenError::NotFound(id.to_owned()));
            }
        },
    };
    file.set_len(0)?;
    file.write_all(&snapshot_line(&record)?)?;
    file.flush()?;
    Ok((record, file))
}

/// A session saved whole by an earlier version (`<id>.json`).
fn read_legacy(dir: &Path, id: &str) -> std::io::Result<Option<SessionRecord>> {
    match std::fs::read_to_string(dir.join(format!("{id}.json"))) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| invalid_data(e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
#[path = "journal_tests.rs"]
mod tests;
