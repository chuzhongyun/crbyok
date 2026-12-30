//! Separate worker. No provider administration privileges in the HTTP service.
use reqwest::{Client, StatusCode};
use sqlx::PgPool;
use std::{env, time::Duration};
use url::Url;
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;

struct Worker {
    client: Client,
    issuer: Url,
    admin: Url,
    secret: String,
}

fn endpoint(value: &str) -> Result<Url> {
    let u = Url::parse(value).map_err(|_| "Invalid identity endpoint")?;
    if (u.scheme() != "https" && !(u.scheme() == "http" && u.host_str() == Some("127.0.0.1")))
        || u.password().is_some()
        || !u.username().is_empty()
        || u.fragment().is_some()
        || u.query().is_some()
    {
        return Err("Invalid identity endpoint");
    }
    Ok(u)
}
impl Worker {
    fn configure() -> Result<Self> {
        let issuer = endpoint(&env::var("OIDC_ISSUER").map_err(|_| "Missing issuer")?)?;
        let realm = issuer
            .path()
            .strip_prefix("/realms/")
            .filter(|r| {
                !r.is_empty()
                    && *r != "master"
                    && r.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
            .ok_or("Invalid dedicated realm")?;
        let mut admin = endpoint(
            &env::var("KEYCLOAK_PRIVATE_ORIGIN").map_err(|_| "Missing identity service")?,
        )?;
        admin.set_path(&format!("/admin/realms/{realm}/users/"));
        let secret = env::var("CLEANUP_CLIENT_SECRET").map_err(|_| "Missing cleanup client")?;
        let client = web_identity::http_builder()
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "Invalid HTTP configuration")?;
        Ok(Self {
            client,
            issuer,
            admin,
            secret,
        })
    }
    async fn deliver(&self, db: &PgPool) -> Result<()> {
        let rows:Vec<(Uuid,String)>=sqlx::query_as("SELECT id,subject FROM accounts WHERE issuer=$1 AND state='deleted' AND identity_removed_at IS NULL ORDER BY id LIMIT 32")
            .bind(self.issuer.as_str()).fetch_all(db).await.map_err(|_|"Cleanup database unavailable")?;
        if rows.is_empty() {
            return Ok(());
        }
        #[derive(serde::Deserialize)]
        struct Token {
            access_token: String,
        }
        let token = self
            .client
            .post(format!("{}/protocol/openid-connect/token", self.issuer))
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", "remote-cleanup"),
                ("client_secret", &self.secret),
            ])
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| "Cleanup authentication failed")?
            .json::<Token>()
            .await
            .map_err(|_| "Invalid cleanup response")?;
        let mut failed = false;
        for (id, subject) in rows {
            // Only Keycloak's canonical local user identifiers, never email or an input URL.
            let Ok(user) = Uuid::parse_str(&subject) else {
                failed = true;
                continue;
            };
            if subject != user.to_string() {
                failed = true;
                continue;
            }
            let endpoint = self
                .admin
                .join(&subject)
                .map_err(|_| "Invalid cleanup path")?;
            let status = self
                .client
                .delete(endpoint)
                .bearer_auth(&token.access_token)
                .send()
                .await
                .map_err(|_| "Cleanup request unavailable")?
                .status();
            if !matches!(status, StatusCode::NO_CONTENT | StatusCode::NOT_FOUND) {
                failed = true;
                continue;
            }
            sqlx::query("UPDATE accounts SET identity_removed_at=now() WHERE id=$1 AND state='deleted' AND identity_removed_at IS NULL")
                .bind(id).execute(db).await.map_err(|_|"Cleanup acknowledgement failed")?;
        }
        if failed {
            return Err("Identity deletion pending");
        }
        Ok(())
    }
}
pub async fn run(pool: PgPool, once: bool) -> Result<()> {
    let worker = Worker::configure()?;
    if !once {
        if let Ok(url) = env::var("DIRECTORY_DATABASE_URL") {
            tokio::spawn(web_account::site::directory::run(url));
        }
    }
    loop {
        let status = worker.deliver(&pool).await;
        if once {
            return status;
        }
        if let Err(error) = status {
            eprintln!("{error}");
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}
