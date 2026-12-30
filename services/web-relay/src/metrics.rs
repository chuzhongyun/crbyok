use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Default)]
pub(crate) struct Metrics {
    pub bytes: AtomicU64,
    pub pairs: AtomicU64,
    pub rejected: AtomicU64,
    in_flight: AtomicU64,
    peak: AtomicU64,
}

struct Pending<'a>(&'a AtomicU64);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

impl Metrics {
    // The relay has no application backlog. Count the single pending send
    // per direction, including sends cancelled on disconnect or shutdown.
    pub fn sending(&self) -> impl Drop + '_ {
        let current = self.in_flight.fetch_add(1, Relaxed) + 1;
        self.peak.fetch_max(current, Relaxed);
        Pending(&self.in_flight)
    }

    pub fn render(&self, routes: usize, connections: usize) -> String {
        format!(
            concat!(
                "web_relay_routes {}\nweb_relay_connections {}\n",
                "web_relay_pairs_total {}\nweb_relay_bytes_total {}\n",
                "web_relay_rejected_total {}\nweb_relay_in_flight {}\n",
                "web_relay_in_flight_peak {}\n"
            ),
            routes,
            connections,
            self.pairs.load(Relaxed),
            self.bytes.load(Relaxed),
            self.rejected.load(Relaxed),
            self.in_flight.load(Relaxed),
            self.peak.load(Relaxed)
        )
    }
}
