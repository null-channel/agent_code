//! Branch context for review only. Checkpoints stay parentless snapshots:
//! the branch tip in the message is never a parent or a restore target.

use crate::checkpoint::{Repo, is_full_object_id};
use crate::error::Result;

/// A change of checkout between the two endpoints of a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchSwitch {
    pub from: String,
    pub to: String,
    /// Comparison target and merge-base commit, if locally available.
    pub base: Option<(String, String)>,
}

struct Checkout {
    branch: String,
    head: Option<String>,
}

impl Repo<'_> {
    fn checkout(&self) -> Result<Checkout> {
        let branch = self
            .top_cmd()
            .no_filters()
            .args(["symbolic-ref", "-q", "HEAD"])
            .probe()?
            .and_then(|name| name.strip_prefix("refs/heads/").map(str::to_owned))
            .unwrap_or_else(|| "detached HEAD".to_owned());
        Ok(Checkout {
            branch,
            head: self.head_commit()?,
        })
    }

    pub(crate) fn checkout_note(&self) -> Result<String> {
        let checkout = self.checkout()?;
        Ok(format!(
            "branch {}\nhead {}\n",
            checkout.branch,
            checkout.head.as_deref().unwrap_or("")
        ))
    }

    fn at_checkpoint(&self, id: &str) -> Result<Option<Checkout>> {
        if !is_full_object_id(id) {
            return Ok(None);
        }
        let Some(commit) = self
            .top_cmd()
            .no_filters()
            .args(["cat-file", "commit", id])
            .probe()?
        else {
            return Ok(None);
        };
        let field = |prefix| commit.lines().find_map(|line| line.strip_prefix(prefix));
        Ok(field("branch ").map(|branch| Checkout {
            branch: branch.to_owned(),
            head: field("head ")
                .filter(|s| is_full_object_id(s))
                .map(str::to_owned),
        }))
    }

    fn review_base(&self, head: &str) -> Result<Option<(String, String)>> {
        let mut target = self.origin_default()?;
        // A local clone may have no origin/HEAD. Prefer remote-tracking refs.
        for (name, reference) in [
            ("origin/main", "refs/remotes/origin/main"),
            ("origin/master", "refs/remotes/origin/master"),
            ("main", "refs/heads/main"),
            ("master", "refs/heads/master"),
        ] {
            if target.is_some() {
                break;
            }
            target = self
                .ref_commit(reference)?
                .map(|tip| (name.to_owned(), tip));
        }
        let Some((name, tip)) = target else {
            return Ok(None);
        };
        let base = self
            .top_cmd()
            .no_filters()
            .args(["merge-base", &tip, head])
            .probe()?;
        Ok(base.filter(|id| is_full_object_id(id)).map(|id| (name, id)))
    }

    pub(crate) fn branch_switch(
        &self,
        from: &str,
        to: Option<&str>,
        initial: Option<String>,
    ) -> Result<Option<BranchSwitch>> {
        let Some(from) = self.at_checkpoint(from)?.map(|c| c.branch).or(initial) else {
            return Ok(None);
        };
        let end = match to {
            None => self.checkout()?,
            Some(id) => match self.at_checkpoint(id)? {
                Some(c) => c,
                // Older checkpoints didn't record a checkout. Only use today's
                // tip for an old turn if its tree exactly matches that snapshot.
                None if is_full_object_id(id) => {
                    let current = self.checkout()?;
                    let Some(head) = &current.head else {
                        return Ok(None);
                    };
                    let trees = self
                        .top_cmd()
                        .no_filters()
                        .args([
                            "rev-parse",
                            &format!("{id}^{{tree}}"),
                            &format!("{head}^{{tree}}"),
                        ])
                        .probe()?
                        .unwrap_or_default();
                    let mut ids = trees.lines();
                    if ids.next().is_none_or(|a| Some(a) != ids.next()) {
                        return Ok(None);
                    }
                    current
                }
                None => return Ok(None),
            },
        };
        if from == end.branch {
            return Ok(None);
        }
        let base = match end.head {
            Some(head) => self.review_base(&head)?,
            None => None,
        };
        Ok(Some(BranchSwitch {
            from,
            to: end.branch,
            base,
        }))
    }
}
