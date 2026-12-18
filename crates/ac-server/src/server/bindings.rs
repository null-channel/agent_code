//! Which sessions were created on an agent a project's own files define.
//!
//! Such a session belongs to that project's trust: while the project is
//! trusted it reopens on the project's current definition; once trust is
//! withdrawn it can finish a turn already running and then neither starts
//! another nor reopens. A session created on the server's own agent is not
//! bound, even when the project later defines an agent with the same id.
//!
//! Kept in the store (one setting, a map from session id to project id), so
//! it survives a restart, and in memory once read.

use std::collections::BTreeMap;

use ac_protocol::{ErrorObject, ProjectId, SessionId};
use ac_store::SettingKey;

use crate::db::Db;

/// Session id to project id, for sessions created on a project's agent.
const PROJECT_AGENT_SESSIONS: SettingKey<BTreeMap<String, String>> =
    SettingKey::new("server.project_agent_sessions");

/// The bound sessions, read from the store on first use.
#[derive(Default)]
pub(crate) struct Bindings {
    map: tokio::sync::Mutex<Option<BTreeMap<String, String>>>,
}

impl Bindings {
    async fn with<T>(
        &self,
        db: &Db,
        f: impl FnOnce(&mut BTreeMap<String, String>) -> (T, bool),
    ) -> Result<T, ErrorObject> {
        let mut guard = crate::probes::profile_async_lock!(BINDINGS, self.map);
        let map = match guard.as_mut() {
            Some(m) => m,
            None => {
                let loaded = db
                    .rpc(|s| async move { s.setting(PROJECT_AGENT_SESSIONS).await })
                    .await?
                    .unwrap_or_default();
                guard.insert(loaded)
            }
        };
        let (out, changed) = f(map);
        if changed {
            let copy = map.clone();
            db.rpc(move |s| async move { s.set_setting(PROJECT_AGENT_SESSIONS, copy).await })
                .await?;
        }
        Ok(out)
    }

    /// Records that `session` runs on an agent `project` defines.
    pub(crate) async fn bind(
        &self,
        db: &Db,
        session: &SessionId,
        project: &ProjectId,
    ) -> Result<(), ErrorObject> {
        let (k, v) = (session.to_string(), project.to_string());
        self.with(db, |m| ((), m.insert(k, v.clone()).as_ref() != Some(&v)))
            .await
    }

    /// Forgets a session (deleted, or never created).
    pub(crate) async fn unbind(&self, db: &Db, session: &SessionId) -> Result<(), ErrorObject> {
        let k = session.to_string();
        self.with(db, |m| ((), m.remove(&k).is_some())).await
    }

    /// True when `session` runs on an agent its project defines.
    pub(crate) async fn is_bound(&self, db: &Db, session: &SessionId) -> Result<bool, ErrorObject> {
        let k = session.to_string();
        self.with(db, |m| (m.contains_key(&k), false)).await
    }
}
