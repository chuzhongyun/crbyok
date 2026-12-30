//! Retains a bounded replay log and streams it to independent subscribers.
//!
//! One `OutputHub` belongs to one transport. Frames are appended to a
//! request-scoped log: the newest window stays in memory, older frames spill to
//! a private temporary file in fixed-size segments, and each RunSSE subscriber
//! reads the log through its own cursor. A subscriber that stops reading blocks
//! only its own pump, never the Run, and never duplicates frames in the hub.
//!
//! The log is bounded twice — 2 MiB of recent frames in memory and 64 MiB of
//! spool segments — because `docs/2.0-plan.md` section 7 allows at most 2 MiB of
//! replay state per transport before spooling. When the spool exceeds its
//! budget the oldest segment is dropped; a subscriber whose cursor falls behind
//! it is reset to the oldest retained frame, and Cursor resends its state.

use std::{
    collections::VecDeque,
    fs::File,
    io::{Read as _, Seek as _, SeekFrom, Write as _},
    sync::Arc,
};

use bytes::Bytes;
use tokio::sync::mpsc;

/// How many frames may wait for one subscriber.
///
/// The pump reads the log with backpressure, so this bounds one subscriber's
/// socket buffer rather than the transport's memory.
pub const OUTPUT_CAPACITY: usize = 1024;

/// Bytes of recent replay history retained in memory per transport.
pub const OUTPUT_REPLAY_BUDGET_BYTES: usize = 2 * 1024 * 1024;

/// Upper bound on recent replay frames, independent of their size.
///
/// A Run that emits many tiny deltas would otherwise retain millions of
/// zero-cost entries inside the byte budget.
pub const OUTPUT_REPLAY_MAX_FRAMES: usize = 4096;

/// Size of one spool segment. Sealing at a fixed size bounds the temporary file
/// that one append can touch and lets the budget drop whole segments.
pub const SPOOL_SEGMENT_BYTES: usize = 8 * 1024 * 1024;

/// Total disk the replay log may retain per transport.
pub const SPOOL_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// Frames one pump reads before yielding to send them.
const REPLAY_BATCH_FRAMES: usize = OUTPUT_CAPACITY;

/// Bytes one pump reads before yielding to send them.
const REPLAY_BATCH_BYTES: usize = 1024 * 1024;

pub struct OutputHub {
    state: parking_lot::Mutex<OutputState>,
    notify: tokio::sync::Notify,
}

struct OutputState {
    /// Sequence number of the next frame emitted.
    next_seq: u64,
    /// First sequence number still replayable.
    oldest_seq: u64,
    /// Recent frames, oldest first.
    memory: VecDeque<(u64, Bytes)>,
    memory_bytes: usize,
    limits: ReplayLimits,
    spool: Option<Spool>,
    closed: bool,
}

#[derive(Clone, Copy)]
struct ReplayLimits {
    memory_bytes: usize,
    memory_frames: usize,
    segment_bytes: usize,
    spool_bytes: usize,
}

impl Default for ReplayLimits {
    fn default() -> Self {
        Self {
            memory_bytes: OUTPUT_REPLAY_BUDGET_BYTES,
            memory_frames: OUTPUT_REPLAY_MAX_FRAMES,
            segment_bytes: SPOOL_SEGMENT_BYTES,
            spool_bytes: SPOOL_BUDGET_BYTES,
        }
    }
}

struct Spool {
    segments: VecDeque<SpoolSegment>,
    bytes: usize,
}

struct SpoolSegment {
    first_seq: u64,
    frames: u64,
    bytes: usize,
    file: Arc<parking_lot::Mutex<File>>,
}

impl Default for OutputHub {
    fn default() -> Self {
        Self::new(Some(ReplayLimits::default()))
    }
}

impl OutputHub {
    fn new(limits: Option<ReplayLimits>) -> Self {
        Self {
            state: parking_lot::Mutex::new(OutputState {
                next_seq: 0,
                oldest_seq: 0,
                memory: VecDeque::new(),
                memory_bytes: 0,
                limits: limits.unwrap_or(ReplayLimits {
                    memory_bytes: OUTPUT_REPLAY_BUDGET_BYTES,
                    memory_frames: OUTPUT_REPLAY_MAX_FRAMES,
                    segment_bytes: SPOOL_SEGMENT_BYTES,
                    spool_bytes: SPOOL_BUDGET_BYTES,
                }),
                spool: limits.map(|_| Spool {
                    segments: VecDeque::new(),
                    bytes: 0,
                }),
                closed: false,
            }),
            notify: tokio::sync::Notify::new(),
        }
    }

    /// A hub that keeps only the in-memory window, used by window tests.
    #[cfg(test)]
    fn memory_only(memory_bytes: usize, memory_frames: usize) -> Self {
        let mut hub = Self::new(None);
        hub.state.get_mut().limits.memory_bytes = memory_bytes;
        hub.state.get_mut().limits.memory_frames = memory_frames;
        hub
    }

    /// A hub with small spool limits, so spill and truncation fit a unit test.
    #[cfg(test)]
    fn with_spool_limits(
        memory_bytes: usize,
        memory_frames: usize,
        segment_bytes: usize,
        spool_bytes: usize,
    ) -> Self {
        Self::new(Some(ReplayLimits {
            memory_bytes,
            memory_frames,
            segment_bytes,
            spool_bytes,
        }))
    }

    pub fn emit(&self, frame: Bytes) -> bool {
        let mut state = self.state.lock();
        if state.closed {
            return false;
        }
        let seq = state.next_seq;
        state.next_seq = state.next_seq.saturating_add(1);
        state.memory_bytes += frame.len();
        state.memory.push_back((seq, frame));
        // Move the oldest frames out of memory before enforcing the window:
        // dropping them would lose replay data the spool can still hold.
        while state.memory_bytes > state.limits.memory_bytes && state.memory.len() > 1 {
            let evicted = state.memory.pop_front().expect("checked non-empty");
            state.memory_bytes -= evicted.1.len();
            state.spill(evicted);
        }
        while state.memory.len() > state.limits.memory_frames && state.memory.len() > 1 {
            let evicted = state.memory.pop_front().expect("checked non-empty");
            state.memory_bytes -= evicted.1.len();
            state.spill(evicted);
        }
        state.refresh_oldest();
        drop(state);
        self.notify.notify_waiters();
        true
    }

    /// Subscribes a reader and replays the log from the oldest retained frame.
    ///
    /// The pump owns its own cursor, so concurrent subscribers do not share a
    /// queue and a stalled consumer only stalls itself. Requires a Tokio
    /// runtime; every caller is an async request path.
    pub fn subscribe(self: &Arc<Self>) -> mpsc::Receiver<Bytes> {
        self.subscribe_inner(false)
    }

    pub(crate) fn subscribe_live(self: &Arc<Self>) -> mpsc::Receiver<Bytes> {
        self.subscribe_inner(true)
    }

    fn subscribe_inner(self: &Arc<Self>, live: bool) -> mpsc::Receiver<Bytes> {
        let (sender, receiver) = mpsc::channel(if live { 8 } else { OUTPUT_CAPACITY });
        let start = self.state.lock().oldest_seq;
        let hub = Arc::clone(self);
        tokio::spawn(async move { hub.pump(start, sender, live).await });
        receiver
    }

    async fn pump(self: Arc<Self>, mut cursor: u64, sender: mpsc::Sender<Bytes>, live: bool) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            loop {
                match self.read(cursor) {
                    Batch::TooOld { .. } if live => {
                        // A live RPC cannot repair a missing tool request by skipping it.
                        return;
                    }
                    Batch::TooOld { oldest } => {
                        cursor = oldest;
                    }
                    Batch::Frames {
                        frames,
                        head,
                        closed,
                    } => {
                        let drained = frames.is_empty();
                        for (seq, frame) in frames {
                            if sender.send(frame).await.is_err() {
                                return;
                            }
                            cursor = seq + 1;
                        }
                        if closed && (cursor >= head || drained) {
                            return;
                        }
                        if cursor >= head {
                            break;
                        }
                    }
                }
            }
            notified.await;
        }
    }

    /// Reads the frames after `cursor`, up to one batch.
    ///
    /// Segment files are read under their own lock and outside the hub lock, so
    /// spilling for another RunSSE writer never waits for a disk read.
    fn read(&self, cursor: u64) -> Batch {
        let (segments, memory, head, closed) = {
            let state = self.state.lock();
            if cursor < state.oldest_seq {
                return Batch::TooOld {
                    oldest: state.oldest_seq,
                };
            }
            let segments = state
                .spool
                .as_ref()
                .map(|spool| {
                    spool
                        .segments
                        .iter()
                        .filter(|segment| segment.first_seq + segment.frames > cursor)
                        .map(|segment| {
                            (Arc::clone(&segment.file), segment.first_seq, segment.frames)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let memory = state
                .memory
                .iter()
                .filter(|(seq, _)| *seq >= cursor)
                .map(|(seq, frame)| (*seq, frame.clone()))
                .collect::<Vec<_>>();
            (segments, memory, state.next_seq, state.closed)
        };

        let mut batch = ReplayBatch::new(REPLAY_BATCH_FRAMES, REPLAY_BATCH_BYTES);
        for (file, first_seq, count) in segments {
            if batch.is_full() {
                break;
            }
            if let Err(error) = batch.read_segment(&file, first_seq, count, cursor) {
                tracing::warn!(%error, "failed to read a replay spool segment; ending the subscription");
                return Batch::Frames {
                    frames: Vec::new(),
                    head: cursor,
                    closed: true,
                };
            }
        }
        for (seq, frame) in memory {
            if batch.is_full() {
                break;
            }
            batch.push(seq, frame);
        }
        Batch::Frames {
            frames: batch.frames,
            head,
            closed,
        }
    }

    /// Total frames emitted so far, retained or not.
    pub fn emitted_frames(&self) -> u64 {
        self.state.lock().next_seq
    }

    /// First sequence number still replayable.
    pub fn oldest_retained(&self) -> u64 {
        self.state.lock().oldest_seq
    }

    /// Frames currently retained for replay.
    pub fn retained_frames(&self) -> usize {
        let state = self.state.lock();
        state.memory.len()
            + state
                .spool
                .as_ref()
                .map(|spool| {
                    spool
                        .segments
                        .iter()
                        .map(|segment| segment.frames as usize)
                        .sum()
                })
                .unwrap_or(0)
    }

    /// Bytes currently retained for replay, in memory and on disk.
    pub fn retained_bytes(&self) -> usize {
        let state = self.state.lock();
        state.memory_bytes + state.spool.as_ref().map(|spool| spool.bytes).unwrap_or(0)
    }

    pub fn close(&self) -> bool {
        let mut state = self.state.lock();
        if state.closed {
            return false;
        }
        state.closed = true;
        drop(state);
        self.notify.notify_waiters();
        true
    }
}

impl OutputState {
    /// Writes one evicted frame to the spool, or drops it when spooling is off
    /// or the write fails.
    fn spill(&mut self, frame: (u64, Bytes)) {
        let limits = self.limits;
        let Some(spool) = self.spool.as_mut() else {
            return;
        };
        let needs_segment = spool
            .segments
            .back()
            .is_none_or(|segment| segment.bytes >= limits.segment_bytes);
        if needs_segment {
            match tempfile::tempfile() {
                Ok(file) => spool.segments.push_back(SpoolSegment {
                    first_seq: frame.0,
                    frames: 0,
                    bytes: 0,
                    file: Arc::new(parking_lot::Mutex::new(file)),
                }),
                Err(error) => {
                    tracing::warn!(%error, "cannot create a replay spool segment; dropping old replay data");
                    self.spool = None;
                    return;
                }
            }
        }
        let segment = spool.segments.back_mut().expect("segment exists");
        let encoded = encode_frame(&frame.1);
        let written = {
            let mut file = segment.file.lock();
            file.seek(SeekFrom::End(0))
                .and_then(|_| file.write_all(&encoded))
        };
        if written.is_err() {
            tracing::warn!("cannot write a replay spool segment; dropping old replay data");
            self.spool = None;
            return;
        }
        segment.frames += 1;
        segment.bytes += encoded.len();
        spool.bytes += encoded.len();
        while spool.bytes > limits.spool_bytes && spool.segments.len() > 1 {
            let dropped = spool.segments.pop_front().expect("checked non-empty");
            spool.bytes -= dropped.bytes;
        }
    }

    fn refresh_oldest(&mut self) {
        self.oldest_seq = self
            .spool
            .as_ref()
            .and_then(|spool| spool.segments.front())
            .map(|segment| segment.first_seq)
            .or_else(|| self.memory.front().map(|(seq, _)| *seq))
            .unwrap_or(self.next_seq);
    }
}

enum Batch {
    TooOld {
        oldest: u64,
    },
    Frames {
        frames: Vec<(u64, Bytes)>,
        head: u64,
        closed: bool,
    },
}

fn encode_frame(frame: &[u8]) -> Vec<u8> {
    let mut encoded = Vec::with_capacity(4 + frame.len());
    encoded.extend_from_slice(&(frame.len() as u32).to_be_bytes());
    encoded.extend_from_slice(frame);
    encoded
}

/// Accumulates one pump read, bounded by frame count and bytes.
struct ReplayBatch {
    frames: Vec<(u64, Bytes)>,
    bytes: usize,
    max_frames: usize,
    max_bytes: usize,
}

impl ReplayBatch {
    fn new(max_frames: usize, max_bytes: usize) -> Self {
        Self {
            frames: Vec::new(),
            bytes: 0,
            max_frames,
            max_bytes,
        }
    }

    fn is_full(&self) -> bool {
        self.frames.len() >= self.max_frames || self.bytes >= self.max_bytes
    }

    fn push(&mut self, seq: u64, frame: Bytes) {
        self.bytes += frame.len();
        self.frames.push((seq, frame));
    }

    /// Reads one segment from `cursor` onwards into the batch.
    fn read_segment(
        &mut self,
        file: &parking_lot::Mutex<File>,
        first_seq: u64,
        count: u64,
        cursor: u64,
    ) -> std::io::Result<()> {
        let skip = cursor.saturating_sub(first_seq);
        let mut file = file.lock();
        file.seek(SeekFrom::Start(0))?;
        for index in 0..count {
            let mut length = [0_u8; 4];
            file.read_exact(&mut length)?;
            let length = u32::from_be_bytes(length) as usize;
            let mut payload = Vec::new();
            payload.try_reserve_exact(length).map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::OutOfMemory, "replay frame too large")
            })?;
            payload.resize(length, 0);
            file.read_exact(&mut payload)?;
            if index < skip {
                continue;
            }
            if self.is_full() {
                break;
            }
            self.push(first_seq + index, Bytes::from(payload));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(index: usize) -> Bytes {
        Bytes::from(index.to_string())
    }

    #[test]
    fn the_memory_window_keeps_the_newest_frames() {
        let hub = OutputHub::memory_only(1024 * 1024, 4096);
        for _ in 0..32 {
            assert!(hub.emit(Bytes::from(vec![0_u8; 256 * 1024])));
        }

        assert_eq!(hub.retained_frames(), 4);
        assert!(hub.retained_bytes() <= 1024 * 1024);
        assert_eq!(hub.emitted_frames(), 32);
    }

    #[test]
    fn the_memory_window_is_bounded_by_frame_count() {
        let hub = OutputHub::memory_only(OUTPUT_REPLAY_BUDGET_BYTES, 100);
        for index in 0..200 {
            assert!(hub.emit(frame(index)));
        }

        assert_eq!(hub.retained_frames(), 100);
        assert_eq!(hub.oldest_retained(), 100);
    }

    #[test]
    fn a_frame_larger_than_the_window_is_still_retained() {
        let hub = OutputHub::memory_only(1024, 4096);
        let large = Bytes::from(vec![1_u8; 2048]);
        assert!(hub.emit(large.clone()));
        assert_eq!(hub.retained_frames(), 1);
        assert_eq!(hub.retained_bytes(), large.len());
    }

    #[tokio::test]
    async fn a_late_subscriber_replays_the_retained_window_in_order() {
        let hub = Arc::new(OutputHub::memory_only(
            OUTPUT_REPLAY_BUDGET_BYTES,
            OUTPUT_REPLAY_MAX_FRAMES,
        ));
        for index in 0..OUTPUT_CAPACITY + 10 {
            assert!(hub.emit(frame(index)));
        }

        let mut receiver = hub.subscribe();
        let mut replayed = Vec::new();
        while replayed.len() < OUTPUT_CAPACITY + 10 {
            let frame = tokio::time::timeout(std::time::Duration::from_secs(5), receiver.recv())
                .await
                .expect("replay does not stall")
                .expect("output stays open");
            replayed.push(String::from_utf8(frame.to_vec()).unwrap());
        }

        assert_eq!(replayed.len(), OUTPUT_CAPACITY + 10);
        assert_eq!(replayed.first().unwrap(), "0");
        assert_eq!(replayed.last().unwrap(), &(OUTPUT_CAPACITY + 9).to_string());
    }

    #[tokio::test]
    async fn spooled_frames_are_replayed_after_the_memory_window_moves_on() {
        // One 256-byte segment and room for two recent frames.
        let hub = Arc::new(OutputHub::with_spool_limits(64, 2, 256, 64 * 1024));
        for index in 0..12 {
            assert!(hub.emit(frame(index)));
        }

        assert_eq!(hub.retained_frames(), 12);
        assert!(hub.retained_bytes() > 0);
        let mut receiver = hub.subscribe();
        let mut replayed = Vec::new();
        while let Some(frame) =
            tokio::time::timeout(std::time::Duration::from_millis(100), receiver.recv())
                .await
                .ok()
                .flatten()
        {
            replayed.push(String::from_utf8(frame.to_vec()).unwrap());
        }

        assert_eq!(
            replayed,
            (0..12).map(|index| index.to_string()).collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn live_subscriber_stops_instead_of_skipping_evicted_frames() {
        let hub = Arc::new(OutputHub::with_spool_limits(32, 1, 64, 128));
        let mut live = hub.subscribe_live();
        for index in 0..60 {
            assert!(hub.emit(frame(index)));
        }
        assert!(hub.oldest_retained() > 0);
        assert!(live.recv().await.is_none());
    }

    #[tokio::test]
    async fn dropping_the_oldest_segment_resets_a_late_subscriber() {
        let hub = Arc::new(OutputHub::with_spool_limits(32, 1, 64, 128));
        for index in 0..60 {
            assert!(hub.emit(frame(index)));
        }

        let oldest = hub.oldest_retained();
        assert!(oldest > 0, "the spool budget must have dropped a segment");
        let mut receiver = hub.subscribe();
        let first = receiver.recv().await.expect("replay starts somewhere");
        assert_eq!(
            String::from_utf8(first.to_vec()).unwrap(),
            oldest.to_string()
        );
    }

    #[tokio::test]
    async fn a_subscriber_that_does_not_read_only_delays_itself() {
        let hub = Arc::new(OutputHub::memory_only(OUTPUT_REPLAY_BUDGET_BYTES, 8192));
        let mut receiver = hub.subscribe();
        let total = OUTPUT_CAPACITY * 2;
        for index in 0..total {
            assert!(hub.emit(frame(index)));
        }

        // Emission never waited for the subscriber; the hub still holds all of
        // it and the pump is parked on a full channel.
        assert_eq!(hub.emitted_frames() as usize, total);
        assert_eq!(hub.retained_frames(), total);

        let mut received = Vec::new();
        while received.len() < total {
            let frame = tokio::time::timeout(std::time::Duration::from_secs(5), receiver.recv())
                .await
                .expect("the pump resumes when the subscriber reads")
                .expect("output stays open");
            received.push(String::from_utf8(frame.to_vec()).unwrap());
        }
        assert_eq!(received.first().unwrap(), "0");
        assert_eq!(received.last().unwrap(), &(total - 1).to_string());
    }

    #[tokio::test]
    async fn subscribing_after_close_replays_the_log_and_then_ends() {
        let hub = Arc::new(OutputHub::memory_only(OUTPUT_REPLAY_BUDGET_BYTES, 4096));
        assert!(hub.emit(Bytes::from_static(b"first")));
        assert!(hub.emit(Bytes::from_static(b"second")));
        assert!(hub.close());

        let mut receiver = hub.subscribe();
        assert_eq!(receiver.recv().await.unwrap(), Bytes::from_static(b"first"));
        assert_eq!(
            receiver.recv().await.unwrap(),
            Bytes::from_static(b"second")
        );
        assert!(receiver.recv().await.is_none());
    }
}
