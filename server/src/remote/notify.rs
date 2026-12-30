//! Zero-certificate lock-screen notification dispatcher (Bark, ntfy, custom Webhook).
//! Enables instant iOS/Android background alerts without requiring an Apple Developer
//! Program subscription or a private APNs relay server.
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use serde_json::json;

use crate::{
    network::NetworkClients,
    storage::{RemoteNotifyProvider, RemoteNotifySettings, Store},
    Error, Result,
};

const DEDUP_WINDOW: Duration = Duration::from_secs(15);
const NOTIFY_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyKind {
    NeedsInput,
    TurnDone,
}

impl NotifyKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::NeedsInput => "needs_input",
            Self::TurnDone => "turn_done",
        }
    }
}

#[derive(Clone)]
pub struct RemoteNotifier {
    store: Store,
    clients: NetworkClients,
    /// Tracks recently emitted `(dedup_id -> Instant)` to prevent notification floods.
    recent: Arc<Mutex<HashMap<u32, Instant>>>,
}

impl RemoteNotifier {
    pub fn new(store: Store, clients: NetworkClients) -> Self {
        Self {
            store,
            clients,
            recent: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn notify_event(
        &self,
        desktop_name: &str,
        desktop_id: &str,
        session_id: &str,
        kind: NotifyKind,
        title: &str,
        body: &str,
        active: &std::collections::BTreeSet<String>,
        event_key: &str,
        interaction: Option<&str>,
    ) {
        let Ok(settings) = self.store.remote_notify_settings().await else {
            return;
        };
        if !settings.enabled || settings.provider == RemoteNotifyProvider::None {
            return;
        }
        match kind {
            NotifyKind::NeedsInput if !settings.notify_needs_input => return,
            NotifyKind::TurnDone if !settings.notify_turn_done => return,
            _ => {}
        }

        let Ok(devices) = self.store.list_remote_devices().await else {
            return;
        };
        let paired = devices.into_iter().map(|d| d.device_id).collect();
        let targets = destinations(&settings, &paired, active);
        let title = if settings.show_title {
            title
        } else {
            "CR BYOK"
        };
        let link = session_url(desktop_id, session_id, interaction);
        for (device, url) in targets {
            let key = format!(
                "{desktop_id}/{session_id}/{}/{event_key}/{device}",
                kind.as_str()
            );
            let dedup_id = fnv1a_31(&key);
            {
                let mut recent = self.recent.lock();
                let now = Instant::now();
                recent.retain(|_, at| now.duration_since(*at) < DEDUP_WINDOW);
                if recent.insert(dedup_id, now).is_some() {
                    continue;
                }
            }
            let secret = if device.is_empty() {
                self.store.remote_notify_secret().await.ok().flatten()
            } else {
                None
            };
            let mut target = settings.clone();
            target.endpoint_url = url;
            if self
                .dispatch(
                    &target,
                    secret.as_deref(),
                    if settings.show_title {
                        desktop_name
                    } else {
                        desktop_id
                    },
                    session_id,
                    kind.as_str(),
                    title,
                    body,
                    &link,
                    dedup_id,
                )
                .await
                .is_err()
            {
                self.recent.lock().remove(&dedup_id);
                tracing::warn!("remote notification dispatch failed");
            }
        }
    }

    pub async fn send_test(&self, desktop_name: &str) -> Result<()> {
        let settings = self.store.remote_notify_settings().await?;
        if !settings.device_endpoints.is_empty() {
            for (device, url) in &settings.device_endpoints {
                if self.store.get_remote_device(device).await?.is_none() {
                    continue;
                }
                let mut target = settings.clone();
                target.endpoint_url = url.clone();
                self.dispatch(
                    &target,
                    None,
                    desktop_name,
                    "test",
                    "test",
                    "CR BYOK",
                    "Test notification",
                    "crbyok://",
                    fnv1a_31(device),
                )
                .await?;
            }
            return Ok(());
        }
        if settings.provider == RemoteNotifyProvider::None || settings.endpoint_url.is_empty() {
            return Err(Error::Config(
                "notification provider and endpoint URL must be configured first".into(),
            ));
        }
        let secret = self.store.remote_notify_secret().await?;
        self.dispatch(
            &settings,
            secret.as_deref(),
            desktop_name,
            "test",
            "test",
            &format!("{desktop_name} · CR BYOK"),
            "Test notification from CR BYOK mobile remote control.",
            "crbyok://",
            fnv1a_31("test"),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn dispatch(
        &self,
        settings: &RemoteNotifySettings,
        secret: Option<&str>,
        desktop_name: &str,
        session_id: &str,
        event_kind: &str,
        title: &str,
        body: &str,
        deep_link: &str,
        dedup_id: u32,
    ) -> Result<()> {
        let client = self.clients.provider_client(NOTIFY_TIMEOUT).await?;
        let response = match settings.provider {
            RemoteNotifyProvider::None => return Ok(()),
            RemoteNotifyProvider::Bark => {
                // Bark natively bridges to Apple APNs via the free App Store Bark app.
                let payload = json!({
                    "title": title,
                    "body": body,
                    "group": format!("crbyok-{desktop_name}"),
                    "url": deep_link,
                    "id": dedup_id.to_string(),
                });
                let mut req = client.post(&settings.endpoint_url).json(&payload);
                if let Some(tok) = secret.filter(|s| !s.is_empty()) {
                    req = req.bearer_auth(tok);
                }
                req.send().await?
            }
            RemoteNotifyProvider::Ntfy => {
                let mut req = client
                    .post(&settings.endpoint_url)
                    .header("Title", title)
                    .header("Click", deep_link)
                    .header("Tags", "computer,robot")
                    .body(body.to_owned());
                if let Some(tok) = secret.filter(|s| !s.is_empty()) {
                    req = req.bearer_auth(tok);
                }
                req.send().await?
            }
            RemoteNotifyProvider::Webhook => {
                let payload = json!({
                    "event": event_kind,
                    "desktop": desktop_name,
                    "session_id": session_id,
                    "title": title,
                    "body": body,
                    "deep_link": deep_link,
                    "notification_id": dedup_id,
                });
                let mut req = client.post(&settings.endpoint_url).json(&payload);
                if let Some(tok) = secret.filter(|s| !s.is_empty()) {
                    req = req.bearer_auth(tok);
                }
                req.send().await?
            }
        };

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            return Err(Error::Provider(format!(
                "notification endpoint returned HTTP {status}: {text}"
            )));
        }
        Ok(())
    }
}

/// 31-bit FNV-1a hash matching BaoCode's stable notification deduplication ID scheme.
pub fn fnv1a_31(input: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in input.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash & 0x7fff_ffff
}

fn session_url(desktop: &str, session: &str, interaction: Option<&str>) -> String {
    let mut url = url::Url::parse("crbyok://session").expect("static session URL");
    url.path_segments_mut().unwrap().push(desktop).push(session);
    if let Some(id) = interaction {
        url.query_pairs_mut().append_pair("interaction", id);
    }
    url.into()
}
fn destinations(
    settings: &RemoteNotifySettings,
    paired: &std::collections::BTreeSet<String>,
    active: &std::collections::BTreeSet<String>,
) -> Vec<(String, String)> {
    if settings.device_endpoints.is_empty() {
        return if settings.provider == RemoteNotifyProvider::Webhook
            || paired.difference(active).next().is_some()
        {
            vec![(String::new(), settings.endpoint_url.clone())]
        } else {
            Vec::new()
        };
    }
    settings
        .device_endpoints
        .iter()
        .filter(|(id, _)| paired.contains(*id) && !active.contains(*id))
        .map(|(id, url)| (id.clone(), url.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_is_per_away_device_and_link_is_encoded() {
        let mut settings = RemoteNotifySettings::default();
        settings.device_endpoints.insert("a".into(), "one".into());
        settings.device_endpoints.insert("b".into(), "two".into());
        let paired = ["a".into(), "b".into()].into_iter().collect();
        assert_eq!(
            destinations(&settings, &paired, &["a".to_string()].into_iter().collect()),
            vec![("b".into(), "two".into())]
        );
        assert_eq!(
            session_url("mac", "a/b", Some("x&y")),
            "crbyok://session/mac/a%2Fb?interaction=x%26y"
        );
    }
    #[test]
    fn fnv1a_31_is_deterministic_and_31_bit() {
        let a = fnv1a_31("desktop1/sessionA/needs_input");
        let b = fnv1a_31("desktop1/sessionA/needs_input");
        let c = fnv1a_31("desktop1/sessionB/needs_input");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a >> 31, 0);
    }
}
