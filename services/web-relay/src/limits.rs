use crate::config::Config;
use parking_lot::Mutex;
use std::{collections::HashMap, net::IpAddr, sync::Arc, time::Duration};
use tokio::time::Instant;

// One Noise transport tag. Reassembly remains end-to-end.
pub const MAX_FRAME: usize = 48 * 1024 + 16;
#[derive(Default)]
struct Counts {
    active: usize,
    sources: HashMap<IpAddr, (usize, Window)>,
}
#[derive(Clone, Default)]
pub(crate) struct Admissions(Arc<Mutex<Counts>>);
pub(crate) struct Permit(Admissions, IpAddr);
impl Admissions {
    pub fn active(&self) -> usize {
        self.0.lock().active
    }

    pub fn enter(&self, ip: IpAddr, cfg: &Config) -> Option<Permit> {
        let mut c = self.0.lock();
        if c.active >= cfg.max_connections {
            return None;
        }
        if c.sources.len() >= cfg.max_connections && !c.sources.contains_key(&ip) {
            c.sources.retain(|_, (n, w)| *n != 0 || !w.expired());
            if c.sources.len() >= cfg.max_connections {
                return None;
            }
        }
        let (n, attempts) = c.sources.entry(ip).or_default();
        if *n >= cfg.per_source || !attempts.allow(1, 32, 32) {
            return None;
        }
        *n += 1;
        c.active += 1;
        Some(Permit(self.clone(), ip))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        let mut c = self.0 .0.lock();
        c.active -= 1;
        if let Some((n, _)) = c.sources.get_mut(&self.1) {
            *n -= 1;
        }
    }
}
pub(crate) struct Window {
    start: Instant,
    frames: usize,
    bytes: usize,
}
impl Default for Window {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            frames: 0,
            bytes: 0,
        }
    }
}
impl Window {
    fn expired(&self) -> bool {
        self.start.elapsed() >= Duration::from_secs(1)
    }
    pub fn allow(&mut self, bytes: usize, frames: usize, limit: usize) -> bool {
        if self.expired() {
            *self = Self::default();
        }
        self.frames += 1;
        self.bytes += bytes;
        self.frames <= frames && self.bytes <= limit
    }
}
