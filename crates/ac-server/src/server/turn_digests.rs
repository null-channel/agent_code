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
use std::sync::Arc;

use ac_protocol::{ErrorObject, ProjectId, SessionId};
use ac_store::SettingKey;
use serde::{Serialize, de::DeserializeOwned};
use tokio::sync::Mutex;

use crate::config::{ConfigDigest, digest_from_hex, digest_hex};
use crate::db::Db;

type Running = BTreeMap<String, String>;

const TURN_CONFIG_DIGESTS: SettingKey<Running> = SettingKey::new("server.turn_config_digests");

/// Project id, then session id, to the digest in hexadecimal.
type Settled = BTreeMap<String, BTreeMap<String, String>>;

const SETTLED_CONFIG_DIGESTS: SettingKey<Settled> =
    SettingKey::new("server.settled_config_digests");

/// These two private settings have a single writer, this server. Load each
/// on first access per server, and serialize changes independently. A new
/// server always reloads both from disk, including during crash repair.
#[derive(Default)]
pub(crate) struct TurnDigests {
    running: Arc<Mutex<Option<Running>>>,
    settled: Arc<Mutex<Option<Settled>>>,
}

/// Keep the last *committed* map. The operation returns its result and
/// whether the map needs writing. An unchanged digest costs no store calls.
async fn with_map<M, T>(
    db: &Db,
    key: SettingKey<M>,
    cache: &Arc<Mutex<Option<M>>>,
    f: impl FnOnce(&mut M) -> (T, bool),
) -> Result<T, ErrorObject>
where
    M: Clone + Default + DeserializeOwned + Serialize + Send + 'static,
{
    #[cfg(server_profiling)]
    let mut guard = crate::profile::TURN_DIGESTS.lock_owned(cache).await;
    #[cfg(not(server_profiling))]
    let mut guard = cache.clone().lock_owned().await;

    let mut map = match guard.take() {
        Some(map) => map,
        None => db
            .rpc(move |s| async move { s.setting(key).await })
            .await?
            .unwrap_or_default(),
    };
    let (out, changed) = f(&mut map);
    if changed {
        // Db's blocking task outlives a cancelled caller. Give it the lock
        // until the write finishes, so another actor cannot race that write.
        // On failure the slot stays empty and the next call reloads it.
        db.rpc(move |s| async move {
            s.set_setting(key, map.clone()).await?;
            *guard = Some(map);
            Ok(())
        })
        .await?;
    } else {
        *guard = Some(map);
    }
    Ok(out)
}

impl TurnDigests {
    /// Records the digest `session`'s turn started with (or, after the
    /// project was trusted during the turn, the digest trusted).
    pub(crate) async fn record(
        &self,
        db: &Db,
        session: &SessionId,
        digest: &ConfigDigest,
    ) -> Result<(), ErrorObject> {
        with_map(db, TURN_CONFIG_DIGESTS, &self.running, |m| {
            let v = digest_hex(digest);
            let changed = m.get(session.as_str()) != Some(&v);
            if changed {
                m.insert(session.to_string(), v);
            }
            ((), changed)
        })
        .await
    }

    /// Forgets `session`'s entry (its turn's check is done).
    pub(crate) async fn forget(&self, db: &Db, session: &SessionId) -> Result<(), ErrorObject> {
        with_map(db, TURN_CONFIG_DIGESTS, &self.running, |m| {
            ((), m.remove(session.as_str()).is_some())
        })
        .await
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
        with_map(db, SETTLED_CONFIG_DIGESTS, &self.settled, |m| {
            let v = digest_hex(digest);
            let changed = m
                .get(project.as_str())
                .and_then(|of| of.get(session.as_str()))
                != Some(&v);
            if changed {
                m.entry(project.to_string())
                    .or_default()
                    .insert(session.to_string(), v);
            }
            ((), changed)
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
        with_map(db, SETTLED_CONFIG_DIGESTS, &self.settled, |m| {
            let mut changed = false;
            if let Some(of) = m.get_mut(&p) {
                for d in of.values_mut() {
                    if *d != v {
                        d.clone_from(&v);
                        changed = true;
                    }
                }
            }
            ((), changed)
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
        with_map(db, SETTLED_CONFIG_DIGESTS, &self.settled, |m| {
            let Some(of) = m.get_mut(&p) else {
                return ((), false);
            };
            let removed = of.remove(&k).is_some();
            if of.is_empty() {
                m.remove(&p);
            }
            ((), removed)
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
        with_map(db, SETTLED_CONFIG_DIGESTS, &self.settled, |m| {
            let digest = m
                .get(project.as_str())
                .and_then(|of| of.get(session.as_str()))
                .and_then(|h| digest_from_hex(h));
            (digest, false)
        })
        .await
    }

    /// The digest `session`'s turn started with, if one was recorded.
    pub(crate) async fn get(
        &self,
        db: &Db,
        session: &SessionId,
    ) -> Result<Option<ConfigDigest>, ErrorObject> {
        with_map(db, TURN_CONFIG_DIGESTS, &self.running, |m| {
            (
                m.get(session.as_str()).and_then(|h| digest_from_hex(h)),
                false,
            )
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ac_store::Store;
    use futures::FutureExt;

    #[tokio::test]
    async fn unchanged_settled_digest_needs_neither_store_nor_running_lock() {
        let db = Db::new(Store::open_in_memory().await.unwrap());
        let digests = TurnDigests::default();
        let project = ProjectId::generate();
        let session = SessionId::generate();
        digests
            .settle(&db, &project, &session, &[1; 32])
            .await
            .unwrap();

        // Once warm, an unchanged digest must finish in the first poll even
        // when another actor is writing the running turns' setting.
        let _guard = digests.running.lock().await;
        digests
            .settle(&db, &project, &session, &[1; 32])
            .now_or_never()
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn concurrent_updates_survive_reloading_both_maps() {
        let db = Db::new(Store::open_in_memory().await.unwrap());
        let digests = TurnDigests::default();
        let project = ProjectId::generate();
        let a = SessionId::generate();
        let b = SessionId::generate();
        tokio::try_join!(
            digests.record(&db, &a, &[1; 32]),
            digests.record(&db, &b, &[2; 32]),
            digests.settle(&db, &project, &a, &[3; 32]),
            digests.settle(&db, &project, &b, &[4; 32]),
        )
        .unwrap();
        digests
            .rebase_settled(&db, &project, &[5; 32])
            .await
            .unwrap();
        digests.forget(&db, &a).await.unwrap();
        digests.forget_settled(&db, &project, &b).await.unwrap();

        let fresh = TurnDigests::default();
        assert_eq!(fresh.get(&db, &a).await.unwrap(), None);
        assert_eq!(fresh.get(&db, &b).await.unwrap(), Some([2; 32]));
        assert_eq!(
            fresh.settled(&db, &project, &a).await.unwrap(),
            Some([5; 32])
        );
        assert_eq!(fresh.settled(&db, &project, &b).await.unwrap(), None);
    }

    #[test]
    fn cancelled_caller_leaves_the_lock_with_the_queued_write() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        rt.block_on(async {
            let db = Db::new(Store::open_in_memory().await.unwrap());
            let digests = TurnDigests::default();
            let session = SessionId::generate();
            assert_eq!(digests.get(&db, &session).await.unwrap(), None);

            // Occupy the only blocking thread until after cancelling record.
            let (release, wait) = tokio::sync::oneshot::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || wait.blocking_recv());
            let pending = digests.record(&db, &session, &[7; 32]).now_or_never();
            assert!(pending.is_none());
            assert!(digests.running.try_lock().is_err());
            release.send(()).unwrap();
            blocker.await.unwrap().unwrap();

            assert_eq!(digests.get(&db, &session).await.unwrap(), Some([7; 32]));
        });
    }

    #[tokio::test]
    async fn failed_write_does_not_publish_or_retain_the_change() {
        // A tuple key cannot be encoded as a JSON object member.
        let key = SettingKey::<BTreeMap<(u8, u8), u8>>::new("test.digest");
        let db = Db::new(Store::open_in_memory().await.unwrap());
        let cache = Arc::default();
        let write = with_map(&db, key, &cache, |m| {
            m.insert((1, 2), 3);
            ((), true)
        })
        .await;
        assert!(write.is_err());
        assert!(cache.lock().await.is_none());
        assert!(
            with_map(&db, key, &cache, |m| (m.is_empty(), false))
                .await
                .unwrap()
        );
    }
}
