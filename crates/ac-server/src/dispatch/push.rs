//! `workspace/status`, `workspace/push` and `workspace/pull_request`: a
//! session's work against its project's remote
//! (docs/machines-and-git.md section 5).
//!
//! Not built yet. Work package M2 owns this file. Until then the calls
//! answer as a server without them would.

use ac_protocol::ErrorObject;
use ac_protocol::methods::{
    WorkspacePullRequestParams, WorkspacePushParams, WorkspaceStatusParams, names,
};

use super::{Ctx, Reply};

pub(super) async fn status(
    _ctx: &mut Ctx<'_>,
    _p: WorkspaceStatusParams,
) -> Result<Reply, ErrorObject> {
    Err(ErrorObject::method_not_found(names::WORKSPACE_STATUS))
}

pub(super) async fn push(
    _ctx: &mut Ctx<'_>,
    _p: WorkspacePushParams,
) -> Result<Reply, ErrorObject> {
    Err(ErrorObject::method_not_found(names::WORKSPACE_PUSH))
}

pub(super) async fn pull_request(
    _ctx: &mut Ctx<'_>,
    _p: WorkspacePullRequestParams,
) -> Result<Reply, ErrorObject> {
    Err(ErrorObject::method_not_found(names::WORKSPACE_PULL_REQUEST))
}
