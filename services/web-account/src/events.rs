//! Single consumer of the read-only Keycloak event feeds. Never log event bodies.
mod checkpoint;
pub(crate) mod keycloak;

use crate::store::Store;
use serde::Deserialize;
use std::{
    env,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::sync::watch;
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    time: i64,
    id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    user_id: Option<String>,
    operation_type: Option<String>,
    resource_path: Option<String>,
    resource_type: Option<String>,
    error: Option<String>,
}

impl Event {
    fn target(&self, admin: bool) -> Result<Option<(&str, &'static str)>> {
        if self.error.as_deref().is_some_and(|v| !v.is_empty()) {
            return Ok(None);
        }
        if !admin {
            let kind = match self.kind.as_deref().ok_or("missing event type")? {
                "UPDATE_PASSWORD" => "password_reset",
                "UPDATE_TOTP" | "REMOVE_TOTP" | "REMOVE_CREDENTIAL" | "UPDATE_CREDENTIAL" => {
                    "mfa_reset"
                }
                "DELETE_ACCOUNT" => "disabled",
                "UPDATE_EMAIL" => "email_changed",
                _ => return Ok(None),
            };
            return self
                .user_id
                .as_deref()
                .filter(|v| !v.is_empty())
                .map(|s| Some((s, kind)))
                .ok_or("missing event user");
        }
        // Realm-wide actions can have a resource type but no resource path.
        let Some(path) = self.resource_path.as_deref() else {
            return match self.resource_type.as_deref() {
                Some(t) if !t.is_empty() && t != "USER" => Ok(None),
                _ => Err("missing user resource"),
            };
        };
        let Some(user) = path.strip_prefix("users/") else {
            return Ok(None);
        };
        let (subject, rest) = user.split_once('/').unwrap_or((user, ""));
        if subject.is_empty() {
            return Err("empty user");
        }
        let op = self.operation_type.as_deref().ok_or("missing operation")?;
        Ok(match rest.split('/').next() {
            Some("") if matches!(op, "UPDATE" | "DELETE") => Some((subject, "disabled")),
            Some("credentials" | "reset-password") => Some((subject, "mfa_reset")),
            _ => None,
        })
    }
    fn key(&self, issuer: &str, subject: &str, kind: &str) -> Uuid {
        // Preserve the V3 compact JSON array, null fields and byte order.
        let bytes = serde_json::to_vec(&(
            issuer,
            &self.id,
            self.time,
            &self.kind,
            &self.operation_type,
            &self.resource_path,
            subject,
            kind,
        ))
        .unwrap();
        Uuid::from_slice(&crate::digest(&bytes)[..16]).unwrap()
    }
}
// A staff event checkpoint lives in its own schema. Re-reading the
// overlap can only move the login barrier forward, never re-enable a session.
pub async fn watch_staff(pool: sqlx::PgPool) {
    async fn poll(db: &sqlx::PgPool, reader: &mut keycloak::Reader) -> Result<()> {
        let start = checkpoint::now()?;
        let since: Option<i64> = sqlx::query_scalar(
            "SELECT (extract(epoch FROM staff_synced)*1000)::bigint FROM site.settings",
        )
        .fetch_one(db)
        .await
        .map_err(|_| "Missing checkpoint")?;
        let since = since.unwrap_or(start - 86400000) - 120000;
        for admin in [false, true] {
            let mut first = 0;
            loop {
                let rows = reader.page(admin, since, first).await?;
                for e in &rows {
                    if e.time > start + 120000 || e.time <= 0 {
                        return Err("Invalid time");
                    }
                    if let Some((subject, _)) = e.target(admin)? {
                        sqlx::query("UPDATE site.staff SET login_after=greatest(login_after,$1) WHERE issuer=$2 AND subject=$3")
       .bind(e.time/1000).bind(reader.issuer.as_str()).bind(subject).execute(db).await.map_err(|_|"Staff update failed")?;
                    }
                }
                if rows.len() < 100 {
                    break;
                }
                first += rows.len();
            }
        }
        sqlx::query("UPDATE site.settings SET staff_synced=to_timestamp($1/1000.0)")
            .bind(start as f64)
            .execute(db)
            .await
            .map_err(|_| "Checkpoint failed")?;
        Ok(())
    }
    let Ok(mut reader) = keycloak::Reader::for_realm(true) else {
        eprintln!("Invalid staff event configuration");
        return;
    };
    loop {
        if poll(&pool, &mut reader).await.is_err() {
            eprintln!("Staff identity reconciliation unavailable")
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
pub struct Sync {
    reader: keycloak::Reader,
    file: PathBuf,
    db: Store,
}
impl Sync {
    pub fn configure(db: Store) -> Result<Self> {
        let file = PathBuf::from(env::var("EVENT_CURSOR").map_err(|_| "missing cursor path")?);
        if !file.is_absolute() {
            return Err("expected absolute cursor path");
        }
        Ok(Self {
            reader: keycloak::Reader::configure()?,
            file,
            db,
        })
    }
    pub async fn once(&mut self) -> Result<usize> {
        let started = checkpoint::now()?;
        let from = checkpoint::read(&self.file, started)? - 120_000;
        let mut count = 0;
        for admin in [false, true] {
            let mut first = 0;
            loop {
                let page = self.reader.page(admin, from, first).await?;
                if page.len() > 100 {
                    return Err("page exceeds limit");
                }
                for event in &page {
                    if event.time <= 0 || event.time > checkpoint::now()? + 120_000 {
                        return Err("invalid event time");
                    }
                    if event.time < from {
                        continue;
                    }
                    if let Some((subject, kind)) = event.target(admin)? {
                        let issuer = self.reader.issuer.as_str();
                        let id = event.key(issuer, subject, kind);
                        self.db
                            .freeze_at(issuer, subject, &id.to_string(), Some(event.time))
                            .await
                            .map_err(|_| "event database unavailable")?;
                        count += 1;
                    }
                }
                if page.len() < 100 {
                    break;
                }
                first += 100;
            }
        }
        checkpoint::save(&self.file, started)?;
        Ok(count)
    }
    pub async fn run(mut self, health: watch::Sender<Option<Instant>>) {
        let mut delay = 1500;
        loop {
            let started = Instant::now();
            match self.once().await {
                Ok(count) => {
                    if health.borrow().is_none() || delay != 1500 {
                        eprintln!(
                            "Identity reconciliation ready: {count} relevant events, {} ms",
                            started.elapsed().as_millis()
                        );
                    }
                    health.send_replace(Some(started));
                    delay = 1500;
                }
                Err(reason) => {
                    eprintln!("Identity reconciliation paused: {reason}");
                    delay = (delay * 2).min(15000);
                }
            }
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
    }
}
#[derive(Clone)]
pub struct Health(watch::Receiver<Option<Instant>>);
impl Health {
    pub fn channel() -> (watch::Sender<Option<Instant>>, Self) {
        let (tx, rx) = watch::channel(None);
        (tx, Self(rx))
    }
    pub fn ready(&self) -> bool {
        self.0.has_changed().is_ok()
            && self
                .0
                .borrow()
                .is_some_and(|t| t.elapsed() < Duration::from_secs(30))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn realm_action_without_path_is_not_a_user_update() {
        for (kind, ok) in [("REALM", true), ("USER", false)] {
            let event: Event = serde_json::from_value(
                serde_json::json!({"time":5,"resourceType":kind,"operationType":"UPDATE"}),
            )
            .unwrap();
            assert_eq!(event.target(true).is_ok(), ok)
        }
    }
    #[test]
    fn v3_event_ids() {
        for (raw, admin, expected) in [
            (
                r#"{"time":1700000000100,"type":"UPDATE_PASSWORD","userId":"用户"}"#,
                false,
                "bbbf2ed02f84256cf854bcc983c9865d",
            ),
            (
                r#"{"time":1700000000100,"id":"abc","operationType":"DELETE","resourcePath":"users/u/credentials/x"}"#,
                true,
                "f30759890f4b91a2260585b42ebf7672",
            ),
        ] {
            let e: Event = serde_json::from_str(raw).unwrap();
            let (user, kind) = e.target(admin).unwrap().unwrap();
            assert_eq!(
                e.key("https://example.org/realms/test", user, kind)
                    .simple()
                    .to_string(),
                expected
            );
        }
    }
    #[test]
    fn checkpoint_validates_before_replacement() {
        let dir = env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("cursor");
        let t = checkpoint::now().unwrap();
        assert!(checkpoint::read(&file, t).is_err());
        for bad in ["", "abc", &(t + 1).to_string(), "1"] {
            std::fs::write(&file, bad).unwrap();
            assert!(checkpoint::read(&file, t).is_err());
        }
        checkpoint::save(&file, t).unwrap();
        assert_eq!(checkpoint::read(&file, t), Ok(t));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
