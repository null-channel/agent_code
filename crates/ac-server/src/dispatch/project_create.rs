//! `project/create`: a project from a name or from a repository's URL
//! (docs/machines-and-git.md section 4).
//!
//! Not built yet. Work package M2 owns this file. Until then the call
//! answers as a server without it would, and the capabilities say nothing
//! can be created.

use std::sync::Arc;

use ac_protocol::ErrorObject;
use ac_protocol::methods::{ProjectCapabilities, ProjectCreateParams, names};

use super::{Ctx, Reply};
use crate::server::Shared;

/// What this server can do to make a project (`capabilities.projects`).
pub(crate) fn capabilities(_shared: &Arc<Shared>) -> ProjectCapabilities {
    ProjectCapabilities::default()
}

pub(super) async fn create(
    _ctx: &mut Ctx<'_>,
    _p: ProjectCreateParams,
) -> Result<Reply, ErrorObject> {
    Err(ErrorObject::method_not_found(names::PROJECT_CREATE))
}
