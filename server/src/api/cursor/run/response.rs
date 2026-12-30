//! Metadata only. Upstream HTTP/2 DATA boundaries need not align with Connect frames.
use super::Input;

pub(super) struct Stats {
    flow: u64,
    started: std::time::Instant,
    frames: u64,
    header: [u8; 5],
    filled: usize,
    remaining: usize,
    terminal: bool,
    invalid: bool,
}

impl Stats {
    pub fn new(input: &Input) -> Self {
        Self {
            flow: input.flow,
            started: input.started,
            frames: 0,
            header: [0; 5],
            filled: 0,
            remaining: 0,
            terminal: false,
            invalid: false,
        }
    }

    pub fn observe(&mut self, mut data: &[u8]) {
        while !data.is_empty() && !self.invalid {
            if self.terminal {
                self.invalid = true;
                return;
            }
            if self.filled < 5 {
                let n = data.len().min(5 - self.filled);
                self.header[self.filled..self.filled + n].copy_from_slice(&data[..n]);
                data = &data[n..];
                self.filled += n;
                if self.filled < 5 {
                    return;
                }
                if self.header[0] > 3 {
                    self.invalid = true;
                    return;
                }
                self.remaining = u32::from_be_bytes(self.header[1..].try_into().unwrap()) as usize;
            }
            let n = data.len().min(self.remaining);
            data = &data[n..];
            self.remaining -= n;
            if self.remaining == 0 {
                self.terminal = self.header[0] & super::connect::END_STREAM_FLAG != 0;
                self.filled = 0;
                self.frames += 1;
                if self.frames == 1 {
                    tracing::info!(
                        flow = self.flow,
                        first_frame_ms = self.started.elapsed().as_millis() as u64,
                        "Cursor Run first response"
                    );
                }
            }
        }
    }

    pub fn complete(&self) -> bool {
        self.terminal && !self.invalid
    }
}

impl Drop for Stats {
    fn drop(&mut self) {
        tracing::info!(
            flow = self.flow,
            frames = self.frames,
            end_stream = self.complete(),
            "Cursor Run download stopped"
        );
    }
}

#[test]
fn count_envelopes_across_data_boundaries_without_buffering_payloads() {
    let input = Input::new(
        axum::body::Body::empty().into_data_stream(),
        std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
        false,
        "test".into(),
    );
    let mut stats = Stats::new(&input);
    stats.observe(&[1, 0, 0]);
    stats.observe(&[0, 2, 5]);
    stats.observe(&[9, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, b'{']);
    assert_eq!(stats.frames, 2);
    assert!(!stats.complete());
    stats.observe(b"}");
    assert!(stats.complete());
    stats.observe(&[0]);
    assert!(!stats.complete());
}
