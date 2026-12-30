use serde_json::{json, Value};
use std::{net::SocketAddr, time::Duration};
use tokio::time::{sleep, Instant};

#[derive(Clone)]
pub struct Authority {
    http: reqwest::Client,
    endpoint: String,
    key: String,
}

impl Authority {
    pub fn new(addr: SocketAddr, key: String) -> Result<Self, &'static str> {
        if !addr.ip().is_loopback() || key.len() != 64 || hex::decode(&key).is_err() {
            return Err("invalid account service configuration");
        }
        let http = reqwest::Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(1)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_millis(1200))
            .build()
            .map_err(|_| "HTTP client unavailable")?;
        Ok(Self {
            http,
            key,
            endpoint: format!("http://{addr}/internal/v1/relay"),
        })
    }
    async fn post(&self, data: Value) -> Option<String> {
        let reply = self
            .http
            .post(&self.endpoint)
            .bearer_auth(&self.key)
            .json(&data)
            .send()
            .await
            .ok()?;
        if !reply.status().is_success() {
            return None;
        }
        reply.text().await.ok().filter(|id| id.len() == 36)
    }
    pub(crate) async fn consume(
        &self,
        route: &str,
        ticket: &str,
        owner: Option<[u8; 32]>,
    ) -> Option<String> {
        self.post(json!({"action":"consume","owner":owner,"route":route,"ticket":ticket}))
            .await
    }
    pub(crate) async fn update(&self, id: &str, action: &str) -> Option<()> {
        (self.post(json!({"action":action,"id":id})).await? == id).then_some(())
    }
    pub(crate) async fn watch(&self, id: &str) {
        // Fail closed on the first failed renewal. A stalled network cannot
        // extend a connection beyond the locally measured deadline.
        loop {
            let until = Instant::now() + Duration::from_secs(30);
            sleep(Duration::from_millis(750)).await;
            if Instant::now() >= until
                || self.update(id, "renew").await.is_none()
                || Instant::now() >= until
            {
                return;
            }
        }
    }
}
