//! Pull requests on GitHub, through the `gh` program. The server never
//! reads `gh`'s token or configuration: it runs the program and reads its
//! exit and output.

use std::path::Path;

use crate::remote_error::RemoteError;
use crate::remote_git::RemoteGit;

/// A pull request to open.
#[derive(Debug, Clone)]
pub struct PullRequestSpec<'a> {
    /// `owner/name` on GitHub.
    pub repo: &'a str,
    /// The branch it is for (already pushed).
    pub branch: &'a str,
    /// Its title.
    pub title: &'a str,
    /// Its description.
    pub body: &'a str,
    /// Open it as a draft.
    pub draft: bool,
}

impl RemoteGit {
    /// The address of the pull request open for `branch`, if any:
    /// `gh pr list --repo <repo> --head <branch> --state open --json url
    /// --limit 1`.
    pub fn open_pull_request(
        &self,
        dir: &Path,
        repo: &str,
        branch: &str,
    ) -> Result<Option<String>, RemoteError> {
        let out = self.gh(
            dir,
            &[
                "pr", "list", "--repo", repo, "--head", branch, "--state", "open", "--json", "url",
                "--limit", "1",
            ],
        )?;
        let list: Vec<serde_json::Value> =
            serde_json::from_str(out.trim()).map_err(|e| RemoteError::Parse {
                what: "gh pr list".to_owned(),
                detail: e.to_string(),
            })?;
        Ok(list
            .first()
            .and_then(|p| p.get("url"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned))
    }

    /// Opens a pull request: `gh pr create --repo <repo> --head <branch>
    /// --title <title> --body <body> [--draft]`. Returns its address.
    pub fn create_pull_request(
        &self,
        dir: &Path,
        spec: &PullRequestSpec<'_>,
    ) -> Result<String, RemoteError> {
        let mut args = vec![
            "pr",
            "create",
            "--repo",
            spec.repo,
            "--head",
            spec.branch,
            "--title",
            spec.title,
            "--body",
            spec.body,
        ];
        if spec.draft {
            args.push("--draft");
        }
        let out = self.gh(dir, &args)?;
        out.lines()
            .rev()
            .map(str::trim)
            .find(|l| l.starts_with("https://") || l.starts_with("http://"))
            .map(str::to_owned)
            .ok_or_else(|| RemoteError::Parse {
                what: "gh pr create".to_owned(),
                detail: "it printed no address".to_owned(),
            })
    }
}
