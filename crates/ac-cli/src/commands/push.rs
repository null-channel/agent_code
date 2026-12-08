//! `agentcode push SESSION` and `agentcode pr SESSION`: commit what a
//! session changed and push its branch (`workspace/push`), then for `pr`
//! open a pull request on GitHub or find the one already open
//! (`workspace/pull_request`). Both work for a session on any computer the
//! server reaches; the server's errors are printed as it gives them, with
//! the end of what `git` or `gh` said.

use ac_client::Client;
use ac_protocol::methods::{
    WorkspacePullRequest, WorkspacePullRequestParams, WorkspacePush, WorkspacePushParams,
    WorkspacePushResult,
};
use ac_protocol::{ErrorCode, SessionId};

use super::{Ctx, capabilities, without_time_limit};
use crate::cli::{PrArgs, PushArgs};
use crate::error::{CliError, CliResult};
use crate::output::{eprintln_err, print_json, println_out};

const CANNOT: &str =
    "this server cannot push a session's work (its agentcode is older than this program)";

fn session_id(value: &str) -> CliResult<SessionId> {
    SessionId::parse(value).map_err(|e| {
        CliError::new(format!(
            "`{value}` is not a session id ({e}); `agentcode sessions` lists them"
        ))
    })
}

fn require(client: &Client) -> CliResult {
    if capabilities(client).workspace.push {
        Ok(())
    } else {
        Err(CliError::new(CANNOT))
    }
}

/// A call error, with "cannot" for a computer whose server lacks the
/// method (an older one the server relays).
fn cannot(e: ac_client::CallError) -> CliError {
    if e.code() == Some(ErrorCode::METHOD_NOT_FOUND) {
        CliError::new("that session's computer cannot push (its agentcode is older)")
    } else {
        e.into()
    }
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// What a push did, in a sentence.
pub fn pushed_text(r: &WorkspacePushResult) -> String {
    match (&r.commit, r.pushed) {
        (Some(c), true) => format!("Committed {} and pushed {}.", short(c), r.branch),
        (None, true) => format!("Pushed {}.", r.branch),
        (Some(c), false) => format!(
            "Committed {} on {}; the remote already had everything else.",
            short(c),
            r.branch
        ),
        (None, false) => format!(
            "Nothing to push: {} has no changes the remote lacks.",
            r.branch
        ),
    }
}

/// `agentcode push`.
pub async fn push(ctx: &Ctx, args: PushArgs) -> CliResult {
    let session_id = session_id(&args.session)?;
    let client = ctx.client().await?;
    require(&client)?;
    let r = client
        .call_with::<WorkspacePush>(
            WorkspacePushParams {
                session_id,
                message: args.message,
                idempotency_key: None,
            },
            without_time_limit(),
        )
        .await
        .map_err(cannot)?;
    if ctx.json() {
        return print_json(&r);
    }
    println_out(&pushed_text(&r))
}

/// `agentcode pr`.
pub async fn pr(ctx: &Ctx, args: PrArgs) -> CliResult {
    let session_id = session_id(&args.session)?;
    let client = ctx.client().await?;
    require(&client)?;
    // Whether `gh` is there is not checked here: the session may be on
    // another computer, whose server answers for itself.
    if !ctx.json() {
        eprintln_err("agentcode: pushing, then opening the pull request");
    }
    let r = client
        .call_with::<WorkspacePullRequest>(
            WorkspacePullRequestParams {
                session_id,
                title: args.title,
                body: args.body,
                draft: args.draft,
                idempotency_key: None,
            },
            without_time_limit(),
        )
        .await
        .map_err(cannot)?;
    if ctx.json() {
        return print_json(&r);
    }
    if r.created {
        println_out(&format!("Opened a pull request: {}", r.url))
    } else {
        println_out(&format!("A pull request is already open: {}", r.url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_push_did() {
        let r = |commit: Option<&str>, pushed| WorkspacePushResult {
            branch: "feature".into(),
            commit: commit.map(str::to_owned),
            pushed,
        };
        let c = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            pushed_text(&r(Some(c), true)),
            "Committed 0123456789ab and pushed feature."
        );
        assert_eq!(pushed_text(&r(None, true)), "Pushed feature.");
        assert!(pushed_text(&r(None, false)).starts_with("Nothing to push"));
    }
}
