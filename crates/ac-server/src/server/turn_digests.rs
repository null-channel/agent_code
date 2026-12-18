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
//!
//! A second setting keeps each session's digest as its last turn ended (or
//! as it was created, or as its project was last trusted), by project, so
//! that a change made while the server was stopped still gets the notice of
//! a change between turns (see `crate::server::trust`).

use std::collections::BTreeMap;

use ac_protocol::{ErrorObject, ProjectId, SessionId};
use ac_store::SettingKey;

use crate::config::{ConfigDigest, digest_from_hex, digest_hex};
use crate::db::Db;

const TURN_CONFIG_DIGESTS: SettingKey<BTreeMap<String, String>> =
    SettingKey::new("server.turn_config_digests");

/// Project id, then session id, to the digest in hexadecimal.
type Settled = BTreeMap<String, BTreeMap<String, String>>;

const SETTLED_CONFIG_DIGESTS: SettingKey<Settled> =
    SettingKey::new("server.settled_config_digests");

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
        let _guard = crate::probes::profile_async_lock!(TURN_DIGESTS, self.lock);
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

    async fn update_settled(
        &self,
        db: &Db,
        f: impl FnOnce(&mut Settled) -> bool + Send + 'static,
    ) -> Result<(), ErrorObject> {
        let _guard = crate::probes::profile_async_lock!(TURN_DIGESTS, self.lock);
        let mut map = db
            .rpc(|s| async move { s.setting(SETTLED_CONFIG_DIGESTS).await })
            .await?
            .unwrap_or_default();
        if f(&mut map) {
            db.rpc(move |s| async move { s.set_setting(SETTLED_CONFIG_DIGESTS, map).await })
                .await?;
        }
        Ok(())
    }

    /// Stores `session`'s digest as its last turn ended (or as it was
    /// created).
    pub(crate) async fn settle(
        &self,
        db: &Db,
        project: &ProjectId,
        session: &SessionId,
        digest: &ConfigDigest,
    ) -> Result<(), ErrorObject> {
        let (p, k, v) = (project.to_string(), session.to_string(), digest_hex(digest));
        self.update_settled(db, move |m| {
            m.entry(p).or_default().insert(k, v.clone()).as_ref() != Some(&v)
        })
        .await
    }

    /// The project was trusted with its files as `digest`: every stored
    /// session of it now compares with that.
    pub(crate) async fn rebase_settled(
        &self,
        db: &Db,
        project: &ProjectId,
        digest: &ConfigDigest,
    ) -> Result<(), ErrorObject> {
        let (p, v) = (project.to_string(), digest_hex(digest));
        self.update_settled(db, move |m| {
            let mut changed = false;
            if let Some(of) = m.get_mut(&p) {
                for d in of.values_mut() {
                    if *d != v {
                        d.clone_from(&v);
                        changed = true;
                    }
                }
            }
            changed
        })
        .await
    }

    /// Forgets a deleted session's stored digest.
    pub(crate) async fn forget_settled(
        &self,
        db: &Db,
        project: &ProjectId,
        session: &SessionId,
    ) -> Result<(), ErrorObject> {
        let (p, k) = (project.to_string(), session.to_string());
        self.update_settled(db, move |m| {
            let Some(of) = m.get_mut(&p) else {
                return false;
            };
            let removed = of.remove(&k).is_some();
            if of.is_empty() {
                m.remove(&p);
            }
            removed
        })
        .await
    }

    /// `session`'s stored digest, if one was stored.
    pub(crate) async fn settled(
        &self,
        db: &Db,
        project: &ProjectId,
        session: &SessionId,
    ) -> Result<Option<ConfigDigest>, ErrorObject> {
        let _guard = crate::probes::profile_async_lock!(TURN_DIGESTS, self.lock);
        let map = db
            .rpc(|s| async move { s.setting(SETTLED_CONFIG_DIGESTS).await })
            .await?
            .unwrap_or_default();
        Ok(map
            .get(&project.to_string())
            .and_then(|of| of.get(&session.to_string()))
            .and_then(|h| digest_from_hex(h)))
    }

    /// The digest `session`'s turn started with, if one was recorded.
    pub(crate) async fn get(
        &self,
        db: &Db,
        session: &SessionId,
    ) -> Result<Option<ConfigDigest>, ErrorObject> {
        let _guard = crate::probes::profile_async_lock!(TURN_DIGESTS, self.lock);
        let map = db
            .rpc(|s| async move { s.setting(TURN_CONFIG_DIGESTS).await })
            .await?
            .unwrap_or_default();
        Ok(map
            .get(&session.to_string())
            .and_then(|h| digest_from_hex(h)))
    }
}
