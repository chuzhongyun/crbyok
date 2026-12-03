//! Orders Bidi messages by append sequence number within explicit limits.

use std::collections::BTreeMap;

/// How many out-of-order messages may wait for their predecessors.
///
/// Cursor ships appends in order and only reorders under retries, so a gap of
/// more than a handful of messages means something is wrong. Retaining more
/// would let a broken or hostile client grow memory without limit; the
/// transport returns a protocol error instead.
pub const MAX_OUT_OF_ORDER: usize = 64;

/// How far ahead of the expected sequence number one message may be.
///
/// A message numbered far beyond `next` would otherwise be retained forever
/// while every following message is buffered behind it.
pub const MAX_SEQUENCE_GAP: i64 = 1024;

/// How many duplicate appends are remembered.
///
/// Cursor retries an append when it does not see a response, so the same
/// sequence number arrives twice. Re-delivering it would run the same turn
/// again, so duplicates are remembered and ignored. Only the recent window is
/// kept: an append replayed from the beginning of a long Run is a new turn from
/// the transport's perspective, and retaining every seqno forever would grow
/// without limit.
pub const DUPLICATE_WINDOW: usize = 1024;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum InboxError {
    /// Buffering the message would exceed [`MAX_OUT_OF_ORDER`].
    #[error(
        "Bidi append backlog exceeds {MAX_OUT_OF_ORDER} out-of-order messages (pending {pending})"
    )]
    TooManyPending { pending: usize },
    /// The sequence number is more than [`MAX_SEQUENCE_GAP`] ahead.
    #[error(
        "Bidi append sequence {seqno} is more than {MAX_SEQUENCE_GAP} ahead of expected {next}"
    )]
    GapTooLarge { seqno: i64, next: i64 },
}

pub struct OrderedInbox<T> {
    next: i64,
    pending: BTreeMap<i64, T>,
    /// Recently accepted sequence numbers, oldest first.
    accepted: std::collections::VecDeque<i64>,
}

impl<T> OrderedInbox<T> {
    pub fn starting_at(next: i64) -> Self {
        Self {
            next,
            pending: BTreeMap::new(),
            accepted: std::collections::VecDeque::new(),
        }
    }

    /// Number of messages waiting for a predecessor.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Accepts `seqno` and returns every message that is now in order.
    ///
    /// A repeated sequence number is reported as [`Push::Duplicate`] and its
    /// payload dropped: Cursor retries appends, and running the same turn twice
    /// would duplicate messages. An oversized backlog or a far-ahead sequence
    /// number is an error the caller must surface rather than silently ignore.
    pub fn push(&mut self, seqno: i64, value: T) -> Result<Vec<(i64, T)>, InboxError> {
        if seqno < self.next || self.pending.contains_key(&seqno) || self.seen(seqno) {
            return Ok(Vec::new());
        }
        if seqno.saturating_sub(self.next) > MAX_SEQUENCE_GAP {
            return Err(InboxError::GapTooLarge {
                seqno,
                next: self.next,
            });
        }
        if self.pending.len() >= MAX_OUT_OF_ORDER {
            return Err(InboxError::TooManyPending {
                pending: self.pending.len(),
            });
        }
        self.remember(seqno);
        self.pending.insert(seqno, value);
        let mut ready = Vec::new();
        while let Some(value) = self.pending.remove(&self.next) {
            ready.push((self.next, value));
            self.next = self.next.saturating_add(1);
        }
        Ok(ready)
    }

    fn seen(&self, seqno: i64) -> bool {
        self.accepted.contains(&seqno)
    }

    fn remember(&mut self, seqno: i64) {
        self.accepted.push_back(seqno);
        while self.accepted.len() > DUPLICATE_WINDOW {
            self.accepted.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_order_messages_are_released_immediately() {
        let mut inbox = OrderedInbox::starting_at(0);
        for seqno in 0..3 {
            assert_eq!(inbox.push(seqno, seqno).unwrap(), vec![(seqno, seqno)]);
        }
        assert_eq!(inbox.pending(), 0);
    }

    #[test]
    fn reordered_messages_are_released_once_the_gap_closes() {
        let mut inbox = OrderedInbox::starting_at(0);
        assert!(inbox.push(2, "c").unwrap().is_empty());
        assert!(inbox.push(1, "b").unwrap().is_empty());
        assert_eq!(inbox.pending(), 2);

        assert_eq!(
            inbox.push(0, "a").unwrap(),
            vec![(0, "a"), (1, "b"), (2, "c")]
        );
        assert_eq!(inbox.pending(), 0);
    }

    #[test]
    fn a_repeated_sequence_number_is_dropped_instead_of_rerun() {
        let mut inbox = OrderedInbox::starting_at(0);
        assert_eq!(inbox.push(0, "a").unwrap(), vec![(0, "a")]);
        // Cursor resends the same append after a lost response.
        assert!(inbox.push(0, "a").unwrap().is_empty());
        assert!(inbox.push(2, "c").unwrap().is_empty());
        assert!(inbox.push(2, "c").unwrap().is_empty());
        assert_eq!(inbox.push(1, "b").unwrap(), vec![(1, "b"), (2, "c")]);
        assert_eq!(inbox.pending(), 0);
    }

    #[test]
    fn a_backlog_beyond_the_limit_is_rejected() {
        let mut inbox = OrderedInbox::starting_at(0);
        for seqno in 1..=MAX_OUT_OF_ORDER as i64 {
            assert!(inbox.push(seqno, seqno).unwrap().is_empty());
        }
        assert_eq!(
            inbox.push(MAX_OUT_OF_ORDER as i64 + 1, 0),
            Err(InboxError::TooManyPending {
                pending: MAX_OUT_OF_ORDER,
            })
        );
        assert_eq!(inbox.pending(), MAX_OUT_OF_ORDER);
    }

    #[test]
    fn a_sequence_number_far_ahead_is_rejected() {
        let mut inbox = OrderedInbox::starting_at(0);
        assert_eq!(
            inbox.push(MAX_SEQUENCE_GAP + 1, "future"),
            Err(InboxError::GapTooLarge {
                seqno: MAX_SEQUENCE_GAP + 1,
                next: 0,
            })
        );
        assert_eq!(inbox.pending(), 0);
        // The boundary itself is still accepted.
        assert!(inbox.push(MAX_SEQUENCE_GAP, "edge").unwrap().is_empty());
    }

    #[test]
    fn the_duplicate_window_is_bounded() {
        let mut inbox = OrderedInbox::starting_at(0);
        for seqno in 0..DUPLICATE_WINDOW as i64 + 10 {
            assert_eq!(inbox.push(seqno, seqno).unwrap(), vec![(seqno, seqno)]);
        }
        assert_eq!(inbox.accepted.len(), DUPLICATE_WINDOW);
    }
}
