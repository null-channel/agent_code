//! [`FakeWorkspace`]: an in-memory workspace with checkpoints and worktrees,
//! for tests of diff, revert and rewind.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ac_protocol::methods::{
    FileChange, FileDiff, FsEncoding, FsEntry, FsEntryKind, FsListResult, FsReadResult,
    WorkspaceCapabilities,
};
use ac_protocol::model::{
    Changes, CheckpointPosition, LineRange, Project, Workspace, WorkspaceSpec, WorktreeWorkspace,
};
use ac_protocol::{SessionId, TurnId};
use async_trait::async_trait;

use crate::services::{WorkspaceCtx, WorkspaceError, WorkspaceService};

type Files = BTreeMap<String, String>;

#[derive(Default)]
struct State {
    files: Files,
    checkpoints: HashMap<String, Files>,
    next: u64,
}

/// One flat in-memory file tree shared by every session, with checkpoints.
/// Write files with [`FakeWorkspace::write`] to simulate what an agent
/// changes during a turn.
#[derive(Default)]
pub struct FakeWorkspace {
    state: Mutex<State>,
}

impl std::fmt::Debug for FakeWorkspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeWorkspace").finish_non_exhaustive()
    }
}

fn lines(s: &str) -> BTreeSet<&str> {
    s.lines().collect()
}

impl FakeWorkspace {
    /// An empty workspace.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes a file.
    pub fn write(&self, path: &str, content: &str) {
        self.lock()
            .files
            .insert(path.to_owned(), content.to_owned());
    }

    /// Deletes a file.
    pub fn remove(&self, path: &str) {
        self.lock().files.remove(path);
    }

    /// A file's content.
    pub fn read_file(&self, path: &str) -> Option<String> {
        self.lock().files.get(path).cloned()
    }

    /// Every file.
    pub fn files(&self) -> BTreeMap<String, String> {
        self.lock().files.clone()
    }

    fn snapshot(&self, id: &str) -> Result<Files, WorkspaceError> {
        self.lock()
            .checkpoints
            .get(id)
            .cloned()
            .ok_or_else(|| WorkspaceError::NotFound(id.to_owned()))
    }
}

fn file_diffs(old: &Files, new: &Files, paths: Option<&[String]>) -> Vec<FileDiff> {
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    let mut out = Vec::new();
    for k in keys {
        if paths.is_some_and(|p| !p.contains(k)) {
            continue;
        }
        let (a, b) = (old.get(k), new.get(k));
        if a == b {
            continue;
        }
        let (la, lb) = (
            a.map(|s| lines(s)).unwrap_or_default(),
            b.map(|s| lines(s)).unwrap_or_default(),
        );
        let added: Vec<&&str> = lb.difference(&la).collect();
        let removed: Vec<&&str> = la.difference(&lb).collect();
        let mut unified = format!("--- a/{k}\n+++ b/{k}\n");
        for r in &removed {
            unified.push_str(&format!("-{r}\n"));
        }
        for a in &added {
            unified.push_str(&format!("+{a}\n"));
        }
        out.push(FileDiff {
            path: k.clone(),
            old_path: None,
            change: match (a, b) {
                (None, _) => FileChange::Added,
                (_, None) => FileChange::Deleted,
                _ => FileChange::Modified,
            },
            unified,
            added: added.len() as u32,
            removed: removed.len() as u32,
            binary: false,
        });
    }
    out
}

#[async_trait]
impl WorkspaceService for FakeWorkspace {
    fn capabilities(&self) -> WorkspaceCapabilities {
        WorkspaceCapabilities {
            checkpoints: true,
            worktrees: true,
            push: false,
        }
    }

    async fn create_worktree(
        &self,
        project: &Project,
        session_id: &SessionId,
        spec: &WorkspaceSpec,
    ) -> Result<Workspace, WorkspaceError> {
        Ok(Workspace::Worktree(WorktreeWorkspace {
            path: format!("{}/.worktrees/{session_id}", project.root),
            branch: spec
                .branch
                .clone()
                .unwrap_or_else(|| format!("agentcode/{session_id}")),
            base_ref: spec.base_ref.clone().unwrap_or_else(|| "HEAD".to_owned()),
        }))
    }

    async fn checkpoint(
        &self,
        _ctx: &WorkspaceCtx,
        _turn_id: &TurnId,
        _position: CheckpointPosition,
    ) -> Result<Option<String>, WorkspaceError> {
        let mut st = self.lock();
        st.next += 1;
        let id = format!("cp{}", st.next);
        let files = st.files.clone();
        st.checkpoints.insert(id.clone(), files);
        Ok(Some(id))
    }

    async fn changes(
        &self,
        _ctx: &WorkspaceCtx,
        before: &str,
        after: &str,
    ) -> Result<Changes, WorkspaceError> {
        let d = file_diffs(&self.snapshot(before)?, &self.snapshot(after)?, None);
        Ok(Changes {
            files: d.len() as u64,
            added: d.iter().map(|f| u64::from(f.added)).sum(),
            removed: d.iter().map(|f| u64::from(f.removed)).sum(),
        })
    }

    async fn diff(
        &self,
        _ctx: &WorkspaceCtx,
        from: &str,
        to: Option<&str>,
        paths: Option<&[String]>,
    ) -> Result<Vec<FileDiff>, WorkspaceError> {
        let old = self.snapshot(from)?;
        let new = match to {
            Some(t) => self.snapshot(t)?,
            None => self.files(),
        };
        Ok(file_diffs(&old, &new, paths))
    }

    async fn revert(
        &self,
        _ctx: &WorkspaceCtx,
        checkpoint: &str,
        paths: Option<&[String]>,
    ) -> Result<Vec<String>, WorkspaceError> {
        let old = self.snapshot(checkpoint)?;
        let mut st = self.lock();
        let changed: Vec<String> = file_diffs(&old, &st.files, paths)
            .into_iter()
            .map(|d| d.path)
            .collect();
        for path in &changed {
            match old.get(path) {
                Some(c) => {
                    st.files.insert(path.clone(), c.clone());
                }
                None => {
                    st.files.remove(path);
                }
            }
        }
        Ok(changed)
    }

    async fn matches_checkpoint(
        &self,
        _ctx: &WorkspaceCtx,
        checkpoint: &str,
    ) -> Result<bool, WorkspaceError> {
        Ok(self.snapshot(checkpoint)? == self.files())
    }

    async fn list(&self, _ctx: &WorkspaceCtx, path: &str) -> Result<FsListResult, WorkspaceError> {
        if path.contains("..") {
            return Err(WorkspaceError::InvalidPath {
                path: path.to_owned(),
            });
        }
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{}/", path.trim_end_matches('/'))
        };
        let entries = self
            .lock()
            .files
            .iter()
            .filter_map(|(k, v)| {
                let rest = k.strip_prefix(&prefix)?;
                (!rest.contains('/')).then(|| FsEntry {
                    name: rest.to_owned(),
                    path: k.clone(),
                    kind: FsEntryKind::File,
                    size: Some(v.len() as u64),
                })
            })
            .collect();
        Ok(FsListResult { entries })
    }

    async fn read(
        &self,
        _ctx: &WorkspaceCtx,
        path: &str,
        _range: Option<LineRange>,
        at: Option<&str>,
    ) -> Result<FsReadResult, WorkspaceError> {
        if path.contains("..") {
            return Err(WorkspaceError::InvalidPath {
                path: path.to_owned(),
            });
        }
        let files = match at {
            Some(cp) => self.snapshot(cp)?,
            None => self.files(),
        };
        let content = files
            .get(path)
            .cloned()
            .ok_or_else(|| WorkspaceError::NotFound(path.to_owned()))?;
        Ok(FsReadResult {
            path: path.to_owned(),
            size: content.len() as u64,
            content,
            encoding: FsEncoding::Utf8,
            truncated: false,
        })
    }
}
