//! The digest of a project's own configuration as each running turn
//! started, kept in the store so it survives a crash.
//!
//! A turn found still running after a restart (or after its actor died)
//! could not compare its project's configuration as it ended. With the
//! digest it started with, repair can tell an honest crash (the files are
//! as they were) from a turn that changed them, and only the second
//! suspends the project's trust (see `crate::actor::watch`).
//!
//! One setting, a map from session id to the digest in hexadecimal. It
//! holds only sessions with a turn running (an entry is removed when the
//! turn's check is done), so it stays small.

use std::collections::BTreeMap;

use ac_protocol::{ErrorObject, SessionId};
use ac_store::SettingKey;

use crate::config::{ConfigDigest, digest_from_hex, digest_hex};
use crate::db::Db;

const TURN_CONFIG_DIGESTS: SettingKey<BTreeMap<String, String>> =
    SettingKey::new("server.turn_config_digests");

/// The running turns' starting digests (see the module documentation).
#[derive(Default)]
pub(crate) struct TurnDigests {
    /// Serialises read-modify-write of the setting.
    lock: tokio::sync::Mutex<()>,
}

impl TurnDigests {
    async fn update(
        &self,
        db: &Db,
        f: impl FnOnce(&mut BTreeMap<String, String>) -> bool + Send + 'static,
    ) -> Result<(), ErrorObject> {
        let _guard = self.lock.lock().await;
        let mut map = db
            .rpc(|s| async move { s.setting(TURN_CONFIG_DIGESTS).await })
            .await?
            .unwrap_or_default();
        if f(&mut map) {
            db.rpc(move |s| async move { s.set_setting(TURN_CONFIG_DIGESTS, map).await })
                .await?;
        }
        Ok(())
    }

    /// Records the digest `session`'s turn started with (or, after the
    /// project was trusted during the turn, the digest trusted).
    pub(crate) async fn record(
        &self,
        db: &Db,
        session: &SessionId,
        digest: &ConfigDigest,
    ) -> Result<(), ErrorObject> {
        let (k, v) = (session.to_string(), digest_hex(digest));
        self.update(db, move |m| m.insert(k, v.clone()).as_ref() != Some(&v))
            .await
    }

    /// Forgets `session`'s entry (its turn's check is done).
    pub(crate) async fn forget(&self, db: &Db, session: &SessionId) -> Result<(), ErrorObject> {
        let k = session.to_string();
        self.update(db, move |m| m.remove(&k).is_some()).await
    }

    /// The digest `session`'s turn started with, if one was recorded.
    pub(crate) async fn get(
        &self,
        db: &Db,
        session: &SessionId,
    ) -> Result<Option<ConfigDigest>, ErrorObject> {
        let _guard = self.lock.lock().await;
        let map = db
            .rpc(|s| async move { s.setting(TURN_CONFIG_DIGESTS).await })
            .await?
            .unwrap_or_default();
        Ok(map
            .get(&session.to_string())
            .and_then(|h| digest_from_hex(h)))
    }
}
