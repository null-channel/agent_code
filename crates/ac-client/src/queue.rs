//! A bounded single-consumer queue between the connection task and one
//! stream handle.
//!
//! Unlike a channel, the sending side can see what the consumer has taken
//! (its cursor) and can throw away what is still buffered. That is what the
//! overflow policy of [`crate::SessionSubscription`] and
//! [`crate::ServerFeed`] needs: when the consumer falls behind, its backlog
//! is dropped and replaced by one resynchronising update, so memory stays
//! bounded however long the consumer stops reading.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};

use futures::task::AtomicWaker;

/// The smallest capacity a queue gets, whatever was configured: room for a
/// lag marker and the resynchronised update that follows it.
const MIN_CAPACITY: usize = 4;

/// How an item moves the consumer's cursor (the last `seq` it has taken).
pub(crate) trait Advance {
    /// Updates `cursor` as the consumer takes this item.
    fn advance(&self, _cursor: &mut Option<u64>) {}
}

struct Inner<T> {
    buf: VecDeque<T>,
    cap: usize,
    /// The sending side is gone: the stream ends once drained.
    tx_gone: bool,
    /// The receiving side is gone: pushes fail.
    rx_gone: bool,
    /// Items thrown away by [`QueueTx::clear`], in total.
    dropped: u64,
    /// The last `seq` the consumer has taken.
    cursor: Option<u64>,
}

struct Shared<T> {
    inner: Mutex<Inner<T>>,
    waker: AtomicWaker,
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, Inner<T>> {
        // A panic while holding the lock leaves plain data behind; keep
        // using it.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What [`QueueTx::push`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Push {
    /// Queued.
    Queued,
    /// The queue is full; the item was not queued.
    Full,
    /// The consumer is gone.
    Closed,
}

/// The connection task's end.
pub(crate) struct QueueTx<T> {
    shared: Arc<Shared<T>>,
}

/// The consumer's end.
pub(crate) struct QueueRx<T> {
    shared: Arc<Shared<T>>,
}

impl<T> std::fmt::Debug for QueueRx<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.shared.lock();
        f.debug_struct("QueueRx")
            .field("buffered", &inner.buf.len())
            .field("cap", &inner.cap)
            .field("dropped", &inner.dropped)
            .finish()
    }
}

/// A queue holding at most `cap` items (at least [`MIN_CAPACITY`]), whose
/// consumer starts at `cursor`.
pub(crate) fn queue<T>(cap: usize, cursor: Option<u64>) -> (QueueTx<T>, QueueRx<T>) {
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            buf: VecDeque::new(),
            cap: cap.max(MIN_CAPACITY),
            tx_gone: false,
            rx_gone: false,
            dropped: 0,
            cursor,
        }),
        waker: AtomicWaker::new(),
    });
    (
        QueueTx {
            shared: shared.clone(),
        },
        QueueRx { shared },
    )
}

impl<T> QueueTx<T> {
    /// Queues an item unless the queue is full or the consumer is gone.
    pub(crate) fn push(&self, item: T) -> Push {
        {
            let mut inner = self.shared.lock();
            if inner.rx_gone {
                return Push::Closed;
            }
            if inner.buf.len() >= inner.cap {
                return Push::Full;
            }
            inner.buf.push_back(item);
        }
        self.shared.waker.wake();
        Push::Queued
    }

    /// Queues the last item the consumer will get (the stream's end),
    /// throwing away what is buffered if there is no room for it.
    pub(crate) fn push_last(&self, item: T) {
        {
            let mut inner = self.shared.lock();
            if inner.buf.len() >= inner.cap {
                let n = inner.buf.len();
                inner.buf.clear();
                inner.dropped += n as u64;
            }
            inner.buf.push_back(item);
        }
        self.shared.waker.wake();
    }

    /// Throws away everything buffered; returns how many items that was.
    pub(crate) fn clear(&self) -> usize {
        let mut inner = self.shared.lock();
        let n = inner.buf.len();
        inner.buf.clear();
        inner.dropped += n as u64;
        n
    }

    /// The last `seq` the consumer has taken.
    pub(crate) fn cursor(&self) -> Option<u64> {
        self.shared.lock().cursor
    }

    /// True when the consumer is gone.
    pub(crate) fn is_closed(&self) -> bool {
        self.shared.lock().rx_gone
    }
}

impl<T> Drop for QueueTx<T> {
    fn drop(&mut self) {
        self.shared.lock().tx_gone = true;
        self.shared.waker.wake();
    }
}

impl<T: Advance> QueueRx<T> {
    fn take(&self) -> Option<Option<T>> {
        let mut inner = self.shared.lock();
        match inner.buf.pop_front() {
            Some(item) => {
                item.advance(&mut inner.cursor);
                Some(Some(item))
            }
            None if inner.tx_gone => Some(None),
            None => None,
        }
    }

    /// The next item; `Ready(None)` once the sender is gone and the queue
    /// is drained.
    pub(crate) fn poll_recv(&mut self, cx: &mut Context<'_>) -> Poll<Option<T>> {
        if let Some(r) = self.take() {
            return Poll::Ready(r);
        }
        self.shared.waker.register(cx.waker());
        // Checked again: an item may have arrived before the registration.
        match self.take() {
            Some(r) => Poll::Ready(r),
            None => Poll::Pending,
        }
    }

    /// Waits for the next item.
    pub(crate) async fn recv(&mut self) -> Option<T> {
        std::future::poll_fn(|cx| self.poll_recv(cx)).await
    }

    /// The next item if one is ready.
    pub(crate) fn try_recv(&mut self) -> Option<T> {
        self.take().flatten()
    }
}

impl<T> QueueRx<T> {
    /// How many items were thrown away because this consumer fell behind.
    pub(crate) fn dropped(&self) -> u64 {
        self.shared.lock().dropped
    }
}

impl<T> Drop for QueueRx<T> {
    fn drop(&mut self) {
        let mut inner = self.shared.lock();
        inner.rx_gone = true;
        inner.buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Advance for u64 {
        fn advance(&self, cursor: &mut Option<u64>) {
            *cursor = Some(*self);
        }
    }

    #[test]
    fn bounded_clearable_and_tracks_the_cursor() {
        let (tx, mut rx) = queue::<u64>(1, Some(0));
        for i in 1..=4 {
            assert_eq!(tx.push(i), Push::Queued);
        }
        assert_eq!(tx.push(5), Push::Full);
        assert_eq!(rx.try_recv(), Some(1));
        assert_eq!(tx.cursor(), Some(1));
        assert_eq!(tx.clear(), 3);
        assert_eq!(rx.dropped(), 3);
        assert_eq!(rx.try_recv(), None);
        assert_eq!(tx.push(9), Push::Queued);
        drop(tx);
        assert_eq!(rx.try_recv(), Some(9));
        assert_eq!(rx.try_recv(), None);
    }

    #[test]
    fn a_gone_consumer_closes_the_queue() {
        let (tx, rx) = queue::<u64>(8, None);
        assert!(!tx.is_closed());
        drop(rx);
        assert!(tx.is_closed());
        assert_eq!(tx.push(1), Push::Closed);
    }
}
