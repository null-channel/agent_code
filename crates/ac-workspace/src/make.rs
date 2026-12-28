//! Making a project's repository: `git init`, the empty first commit,
//! `git clone` and `gh repo create`.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::remote_error::RemoteError;
use crate::remote_git::{Reach, RemoteGit};
use crate::remote_url::{is_directory_url, secrets_of};

/// The transports a clone of a URL a client gave may use. Remote helpers
/// (`ext::` runs a command) are refused.
const CLONE_PROTOCOLS: &str = "file:git:http:https:ssh";

/// The message of the empty first commit of a new GitHub repository.
pub const FIRST_COMMIT_MESSAGE: &str = "Initial commit";

impl RemoteGit {
    /// `git init` in `dir`, which exists.
    pub fn init(&self, dir: &Path) -> Result<(), RemoteError> {
        self.git(dir, &["init", "--quiet"], self.limits.push, Reach::Local)?;
        Ok(())
    }

    /// One empty commit on the branch `git init` made, so that the
    /// repository can be pushed and cloned.
    pub fn first_commit(&self, dir: &Path) -> Result<(), RemoteError> {
        self.git(
            dir,
            &[
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                FIRST_COMMIT_MESSAGE,
            ],
            self.limits.push,
            Reach::Local,
        )?;
        Ok(())
    }

    /// Clones `url` into `target`, which must not exist yet or be an empty
    /// directory; its parent must exist. Credentials in `url` are used and
    /// never appear in an error.
    pub fn clone_into(&self, url: &str, target: &Path) -> Result<(), RemoteError> {
        if url.starts_with('-') {
            return Err(RemoteError::param("url", "a URL cannot begin with `-`"));
        }
        let parent = target
            .parent()
            .ok_or_else(|| RemoteError::param("directory", "has no parent directory"))?;
        let secrets = secrets_of(url);
        let mut args = vec![
            "clone".into(),
            "--quiet".into(),
            "--".into(),
            std::ffi::OsString::from(url),
        ];
        args.push(target.as_os_str().to_owned());
        let env: &[(&str, &str)] = if is_directory_url(url) {
            &[]
        } else {
            &[("GIT_ALLOW_PROTOCOL", CLONE_PROTOCOLS)]
        };
        self.git_ran(
            parent,
            &args,
            self.limits.clone,
            (Reach::Network, env),
            &secrets,
        )?
        .ok("git clone")?;
        Ok(())
    }

    /// Personal login and organizations where this login can create repositories.
    /// `gh` follows the GraphQL cursor and prints one JSON object per page.
    pub fn github_owners(&self) -> Result<(String, Vec<String>), RemoteError> {
        const QUERY: &str = "query=query($endCursor: String) {
            viewer {
                login
                organizations(first: 100, after: $endCursor) {
                    nodes { login viewerCanCreateRepositories }
                    pageInfo { hasNextPage endCursor }
                }
            }
        }";
        let out = self.gh_with_limit(
            Path::new("."),
            &["api", "graphql", "--paginate", "-f", QUERY],
            self.limits.fetch,
        )?;
        let invalid = || RemoteError::Parse {
            what: "gh api graphql".into(),
            detail: "expected a GitHub login and organizations".into(),
        };
        let mut login = None;
        let mut orgs = BTreeMap::new();
        for page in serde_json::Deserializer::from_str(&out).into_iter::<Value>() {
            let page = page.map_err(|_| invalid())?;
            let viewer = &page["data"]["viewer"];
            let user = viewer["login"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?;
            if login.get_or_insert_with(|| user.to_owned()) != user {
                return Err(invalid());
            }
            for org in viewer["organizations"]["nodes"]
                .as_array()
                .ok_or_else(invalid)?
            {
                if org["viewerCanCreateRepositories"] == true {
                    let name = org["login"].as_str().ok_or_else(invalid)?;
                    orgs.insert(name.to_ascii_lowercase(), name.to_owned());
                }
            }
        }
        Ok((login.ok_or_else(invalid)?, orgs.into_values().collect()))
    }

    /// `gh repo create [owner/]name`, with what `dir` holds pushed to `origin`.
    pub fn github_create(&self, dir: &Path, name: &str, public: bool) -> Result<(), RemoteError> {
        let visibility = if public { "--public" } else { "--private" };
        let source = dir.as_os_str().to_owned();
        self.gh(
            dir,
            &[
                "repo".into(),
                "create".into(),
                std::ffi::OsString::from(name),
                visibility.into(),
                "--source".into(),
                source,
                "--remote".into(),
                "origin".into(),
                "--push".into(),
            ],
        )?;
        Ok(())
    }
}
