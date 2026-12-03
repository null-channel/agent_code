//! Scoped file access for clients: `fs/list`, `fs/read` and `fs/search`.
//!
//! Every path is resolved against an allowed root; anything that escapes it,
//! through `..`, an absolute path or a symbolic link, is refused with an
//! error that maps to `invalid_params` naming the field. Listing and search
//! respect `.gitignore`, `.ignore` and `.git/info/exclude`, in git
//! repositories and outside them, and never descend into `.git`. A path
//! inside any `.git` directory (or naming a `.git` file) is refused like an
//! escape.

pub(crate) mod list;
pub(crate) mod path;
pub(crate) mod read;
pub(crate) mod search;

use std::path::Path;

use ignore::WalkBuilder;

/// Limits for file access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FsLimits {
    /// The most bytes `fs/read` returns; longer content is cut and marked
    /// `truncated`.
    pub read_max_bytes: u64,
    /// `fs/search`'s limit when the request gives none.
    pub search_default_limit: u32,
    /// The largest limit `fs/search` accepts; larger requests are clamped.
    pub search_max_limit: u32,
    /// Content search skips files larger than this.
    pub search_max_file_bytes: u64,
    /// A content match's line is cut to this many characters.
    pub search_max_line_chars: usize,
    /// Also apply the user's global gitignore (`core.excludesFile`).
    pub global_gitignore: bool,
}

impl Default for FsLimits {
    fn default() -> Self {
        Self {
            read_max_bytes: 1024 * 1024,
            search_default_limit: 200,
            search_max_limit: 5000,
            search_max_file_bytes: 2 * 1024 * 1024,
            search_max_line_chars: 400,
            global_gitignore: true,
        }
    }
}

/// A walker over `dir` that respects ignore files, includes hidden files,
/// skips every `.git` directory and file (nested ones too), and does not follow symbolic links.
pub(crate) fn walker(dir: &Path, limits: &FsLimits) -> WalkBuilder {
    let mut b = WalkBuilder::new(dir);
    b.hidden(false)
        .follow_links(false)
        .parents(true)
        .require_git(false)
        .git_ignore(true)
        .git_exclude(true)
        .ignore(true)
        .git_global(limits.global_gitignore)
        .filter_entry(|e| !path::is_git_dir_name(&e.file_name().to_string_lossy()));
    b
}
