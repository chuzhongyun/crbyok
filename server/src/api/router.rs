//! Builds the top-level server router.

use crate::{
    cursor::{remote_host::RemoteHostRpc, transport::TransportRegistry},
    network::NetworkClients,
    Result,
};

pub fn router(
    registry: TransportRegistry,
    clients: NetworkClients,
    remote_host_rpc: RemoteHostRpc,
) -> Result<axum::Router> {
    super::cursor::router(registry, clients, remote_host_rpc)
}
