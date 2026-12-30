//! Discovers CR BYOK desktop hosts on the local network via DNS-SD (`_crbyok._tcp.local.`).
use std::{collections::BTreeMap, sync::Arc};

use mdns_sd::{ServiceDaemon, ServiceEvent};
use parking_lot::RwLock;
use remote_link::MDNS_SERVICE_TYPE;
use serde::Serialize;
use tauri::Emitter;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NearbyComputer {
    pub fullname: String,
    pub name: String,
    pub public_key_b64url: String,
    pub pairing: bool,
    pub addrs: Vec<String>,
}

#[derive(Clone)]
pub struct LanDiscovery {
    found: Arc<RwLock<BTreeMap<String, NearbyComputer>>>,
}

impl LanDiscovery {
    pub fn start(app: tauri::AppHandle) -> Self {
        let found: Arc<RwLock<BTreeMap<String, NearbyComputer>>> =
            Arc::new(RwLock::new(BTreeMap::new()));
        let sink = found.clone();
        std::thread::spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let Ok(daemon) = ServiceDaemon::new() else {
                    return;
                };
                let Ok(receiver) = daemon.browse(MDNS_SERVICE_TYPE) else {
                    return;
                };
                while let Ok(event) = receiver.recv() {
                    match event {
                        ServiceEvent::ServiceResolved(resolved) => {
                            let fullname = resolved.get_fullname().to_owned();
                            let name = fullname.split('.').next().unwrap_or(&fullname).to_owned();
                            let props = resolved.get_properties();
                            let Some(pubkey) = props.get_property_val_str("k") else {
                                continue;
                            };
                            let pairing = props.get_property_val_str("p") == Some("1");
                            let port = resolved.get_port();
                            let addrs = resolved
                                .get_addresses()
                                .iter()
                                .map(|ip| {
                                    std::net::SocketAddr::new(ip.to_ip_addr(), port).to_string()
                                })
                                .collect::<Vec<_>>();
                            let snapshot = {
                                let mut guard = sink.write();
                                guard.insert(
                                    fullname.clone(),
                                    NearbyComputer {
                                        fullname,
                                        name,
                                        public_key_b64url: pubkey.to_owned(),
                                        pairing,
                                        addrs,
                                    },
                                );
                                guard.values().cloned().collect::<Vec<_>>()
                            };
                            let _ = app.emit("remote://nearby", snapshot);
                        }
                        ServiceEvent::ServiceRemoved(_, fullname) => {
                            let snapshot = {
                                let mut guard = sink.write();
                                guard.remove(&fullname);
                                guard.values().cloned().collect::<Vec<_>>()
                            };
                            let _ = app.emit("remote://nearby", snapshot);
                        }
                        _ => {}
                    }
                }
            }));
        });
        Self { found }
    }

    pub fn list(&self) -> Vec<NearbyComputer> {
        self.found.read().values().cloned().collect()
    }
}
