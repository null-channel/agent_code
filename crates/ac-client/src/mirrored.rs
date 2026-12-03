//! A session subscription paired with its mirror.

use ac_protocol::methods::SessionItems;

use crate::client::Client;
use crate::error::CallError;
use crate::mirror::{Applied, SessionMirror};
use crate::subscription::{SessionSubscription, SessionUpdate};

/// A [`SessionSubscription`] whose updates are applied to a
/// [`SessionMirror`] as they are read.
#[derive(Debug)]
pub struct MirroredSession {
    sub: SessionSubscription,
    mirror: SessionMirror,
}

impl MirroredSession {
    /// Pairs a subscription with a mirror (usually a new one).
    pub fn new(sub: SessionSubscription, mirror: SessionMirror) -> Self {
        Self { sub, mirror }
    }

    /// Waits for the next update, applies it and returns it with what
    /// applying it did. `None` once the subscription has ended.
    ///
    /// When the mirror cannot use a subscribe result (a replay that skips
    /// a `seq`, or one that reaches a mirror without a snapshot), the client
    /// is asked to resubscribe for a snapshot, which a later update brings.
    pub async fn next(&mut self) -> Option<(SessionUpdate, Applied)> {
        let update = self.sub.next().await?;
        let applied = self.apply(&update);
        Some((update, applied))
    }

    /// Applies every update that is ready without waiting. Returns how many
    /// were applied.
    pub fn drain(&mut self) -> usize {
        let mut n = 0;
        while let Some(update) = self.sub.try_next() {
            self.apply(&update);
            n += 1;
        }
        n
    }

    fn apply(&mut self, update: &SessionUpdate) -> Applied {
        let applied = self.mirror.apply_update(update);
        if matches!(update, SessionUpdate::Synced(_))
            && matches!(applied, Applied::NeedsResync | Applied::NotSynced)
        {
            self.sub.resync();
        }
        applied
    }

    /// The mirror.
    pub fn mirror(&self) -> &SessionMirror {
        &self.mirror
    }

    /// The subscription.
    pub fn subscription(&self) -> &SessionSubscription {
        &self.sub
    }

    /// Fetches the next older page with `session/items` and applies it.
    /// Returns `false`, without calling, when nothing older exists.
    pub async fn load_older(
        &mut self,
        client: &Client,
        limit: Option<u32>,
    ) -> Result<bool, CallError> {
        let Some(params) = self.mirror.older_page_params(limit) else {
            return Ok(false);
        };
        let page = client.call::<SessionItems>(params).await?;
        self.mirror.apply_page(&page);
        Ok(true)
    }

    /// Splits into the subscription and the mirror.
    pub fn into_parts(self) -> (SessionSubscription, SessionMirror) {
        (self.sub, self.mirror)
    }
}
