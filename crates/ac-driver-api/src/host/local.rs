//! [`LocalHost`]: a [`DriverHost`] on the real filesystem and real child
//! processes, rooted at a directory.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;

use super::terminal::{Terminal, wait_exit};
use super::{DriverHost, HostError, TerminalExit, TerminalId, TerminalOutput, TerminalSpec};

/// A host backed by the real filesystem and child processes, confined to a
/// root directory. Paths are resolved against the root; `..` and symlinks
/// that lead outside it are refused. Commands run with the root (or a `cwd`
/// inside it) as working directory and are killed when released or when the
/// host is dropped.
///
/// It applies no other policy, so it suits tests, the mock driver and
/// embeddings that trust the agent; the server implements its own host.
pub struct LocalHost {
    root: PathBuf,
    terminals: Mutex<HashMap<TerminalId, Terminal>>,
    next_id: AtomicU64,
}

impl std::fmt::Debug for LocalHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalHost")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl LocalHost {
    /// A host rooted at `root`, which must exist. The root is canonicalised.
    pub fn new(root: impl AsRef<Path>) -> std::io::Result<Self> {
        Ok(Self {
            root: std::fs::canonicalize(root)?,
            terminals: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        })
    }

    /// The canonical root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves a path given to the host to an absolute path inside the
    /// root, or [`HostError::OutsideWorkspace`].
    pub fn resolve(&self, path: &str) -> Result<PathBuf, HostError> {
        let outside = || HostError::OutsideWorkspace {
            path: path.to_owned(),
        };
        let given = Path::new(path);
        let joined = if given.is_absolute() {
            given.to_path_buf()
        } else {
            self.root.join(given)
        };
        let mut normal = PathBuf::new();
        for c in joined.components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !normal.pop() {
                        return Err(outside());
                    }
                }
                other => normal.push(other),
            }
        }
        if !normal.starts_with(&self.root) {
            return Err(outside());
        }
        // Follow symlinks in the part that exists.
        let mut existing = normal.as_path();
        loop {
            if let Ok(real) = std::fs::canonicalize(existing) {
                if !real.starts_with(&self.root) {
                    return Err(outside());
                }
                break;
            }
            match existing.parent() {
                Some(p) => existing = p,
                None => break,
            }
        }
        Ok(normal)
    }

    fn with_terminal<T>(
        &self,
        id: &TerminalId,
        f: impl FnOnce(&Terminal) -> T,
    ) -> Result<T, HostError> {
        let terminals = self
            .terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        terminals
            .get(id)
            .map(f)
            .ok_or_else(|| HostError::UnknownTerminal { id: id.0.clone() })
    }
}

fn io_error(path: &str, e: &std::io::Error) -> HostError {
    if e.kind() == ErrorKind::NotFound {
        HostError::NotFound {
            path: path.to_owned(),
        }
    } else {
        HostError::Io {
            message: format!("{path}: {e}"),
        }
    }
}

/// Lines `line..line+limit` (1-based) of `text`, keeping line endings.
fn slice_lines(text: &str, line: Option<u32>, limit: Option<u32>) -> String {
    if line.is_none() && limit.is_none() {
        return text.to_owned();
    }
    let skip = line.map_or(0, |l| l.saturating_sub(1) as usize);
    let take = limit.map_or(usize::MAX, |l| l as usize);
    text.split_inclusive('\n').skip(skip).take(take).collect()
}

#[async_trait]
impl DriverHost for LocalHost {
    async fn read_text_file(
        &self,
        path: &str,
        line: Option<u32>,
        limit: Option<u32>,
    ) -> Result<String, HostError> {
        let full = self.resolve(path)?;
        let text = tokio::fs::read_to_string(&full)
            .await
            .map_err(|e| io_error(path, &e))?;
        Ok(slice_lines(&text, line, limit))
    }

    async fn write_text_file(&self, path: &str, content: &str) -> Result<(), HostError> {
        let full = self.resolve(path)?;
        if let Some(parent) = full.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| io_error(path, &e))?;
        }
        tokio::fs::write(&full, content)
            .await
            .map_err(|e| io_error(path, &e))
    }

    async fn create_terminal(&self, spec: TerminalSpec) -> Result<TerminalId, HostError> {
        let cwd = match &spec.cwd {
            Some(c) => self.resolve(c)?,
            None => self.root.clone(),
        };
        let terminal = Terminal::spawn(&spec, &cwd)?;
        let id = TerminalId(format!(
            "term-{}",
            self.next_id.fetch_add(1, Ordering::Relaxed)
        ));
        self.terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone(), terminal);
        Ok(id)
    }

    async fn terminal_output(&self, id: &TerminalId) -> Result<TerminalOutput, HostError> {
        self.with_terminal(id, Terminal::output)
    }

    async fn wait_for_terminal_exit(&self, id: &TerminalId) -> Result<TerminalExit, HostError> {
        let rx = self.with_terminal(id, Terminal::exit_receiver)?;
        wait_exit(rx).await
    }

    async fn kill_terminal(&self, id: &TerminalId) -> Result<(), HostError> {
        self.with_terminal(id, Terminal::kill)
    }

    async fn release_terminal(&self, id: &TerminalId) -> Result<(), HostError> {
        // Dropping the terminal kills the process if it still runs.
        self.terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id)
            .map(drop)
            .ok_or_else(|| HostError::UnknownTerminal { id: id.0.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::slice_lines;

    #[test]
    fn slices_lines() {
        let t = "a\nb\nc\n";
        assert_eq!(slice_lines(t, None, None), t);
        assert_eq!(slice_lines(t, Some(2), None), "b\nc\n");
        assert_eq!(slice_lines(t, Some(2), Some(1)), "b\n");
        assert_eq!(slice_lines(t, None, Some(1)), "a\n");
        assert_eq!(slice_lines(t, Some(9), None), "");
    }
}
