//! Which shown notification opens which session, for the one handler that
//! listens for clicks. Bounded: past [`MAX_PENDING`] the oldest are forgotten
//! (a click on one of those still raises nothing), so a day of notifications
//! nobody closes costs a few kilobytes and no threads.

use std::collections::VecDeque;

use super::OpenSession;

/// The most notifications remembered at once.
pub const MAX_PENDING: usize = 32;

/// Shown notifications by the id the notification server gave them, oldest
/// first.
#[derive(Debug)]
pub struct Pending {
    cap: usize,
    items: VecDeque<(u32, OpenSession)>,
}

impl Default for Pending {
    fn default() -> Self {
        Self::new(MAX_PENDING)
    }
}

impl Pending {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            items: VecDeque::new(),
        }
    }

    /// Remembers that notification `id` opens `open`, forgetting the oldest
    /// past the bound.
    pub fn insert(&mut self, id: u32, open: OpenSession) {
        self.items.retain(|(i, _)| *i != id);
        self.items.push_back((id, open));
        while self.items.len() > self.cap {
            self.items.pop_front();
        }
    }

    /// What a click on `id` opens; forgets it.
    pub fn take(&mut self, id: u32) -> Option<OpenSession> {
        let at = self.items.iter().position(|(i, _)| *i == id)?;
        self.items.remove(at).map(|(_, open)| open)
    }

    /// Forgets `id` (it was closed).
    pub fn forget(&mut self, id: u32) {
        self.items.retain(|(i, _)| *i != id);
    }

    /// The id of a notification still shown for the same session, which a
    /// new one replaces instead of piling up beside it; 0 for none (the
    /// notification protocol's "replaces nothing").
    pub fn replaces(&self, open: &OpenSession) -> u32 {
        self.items
            .iter()
            .rev()
            .find(|(_, o)| o == open)
            .map_or(0, |(i, _)| *i)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}
