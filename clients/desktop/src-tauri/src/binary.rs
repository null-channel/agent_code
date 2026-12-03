//! Finding the `agentcode` binary: bundled beside the app when packaged,
//! otherwise the first one on `PATH`. When neither exists the web view shows
//! a screen that says what is missing (see `src/missing.tsx`).
//!
//! Only starting a local server needs the binary. A server that is already
//! running is reached through its socket, and WebSocket and ssh servers do
//! not need it at all.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// The binary's file name.
pub const BINARY_NAME: &str = "agentcode";

/// Where the binary was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BinarySource {
    /// Beside the app's own executable (a packaged app ships it there).
    Bundled,
    /// A directory on `PATH`.
    Path,
}

/// A binary that exists and is executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundBinary {
    pub path: PathBuf,
    pub source: BinarySource,
}

/// The result of a lookup: what was found, and every place that was tried
/// (in order), for the "missing" screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BinaryLookup {
    pub found: Option<FoundBinary>,
    pub searched: Vec<PathBuf>,
}

/// Looks for the binary beside `exe_dir` (the directory of the running app),
/// then in each directory of `path_var` (the value of `PATH`).
pub fn find_binary(exe_dir: Option<&Path>, path_var: Option<&OsStr>) -> BinaryLookup {
    let mut searched = Vec::new();
    if let Some(dir) = exe_dir {
        let candidate = dir.join(BINARY_NAME);
        if is_executable(&candidate) {
            return BinaryLookup {
                found: Some(FoundBinary {
                    path: candidate,
                    source: BinarySource::Bundled,
                }),
                searched: vec![dir.join(BINARY_NAME)],
            };
        }
        searched.push(candidate);
    }
    if let Some(paths) = path_var {
        for dir in std::env::split_paths(paths) {
            // An empty entry means the current directory, which a desktop app
            // does not control; skip it, as relative entries.
            if dir.as_os_str().is_empty() || dir.is_relative() {
                continue;
            }
            let candidate = dir.join(BINARY_NAME);
            if is_executable(&candidate) {
                searched.push(candidate.clone());
                return BinaryLookup {
                    found: Some(FoundBinary {
                        path: candidate,
                        source: BinarySource::Path,
                    }),
                    searched,
                };
            }
            searched.push(candidate);
        }
    }
    BinaryLookup {
        found: None,
        searched,
    }
}

/// The lookup for this process: beside `current_exe`, then `PATH`.
pub fn find_for_this_process() -> BinaryLookup {
    let exe = std::env::current_exe().ok();
    let exe_dir = exe.as_deref().and_then(Path::parent);
    let path = std::env::var_os("PATH");
    find_binary(exe_dir, path.as_deref())
}

/// A regular file (after following links) with an execute bit.
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests;
