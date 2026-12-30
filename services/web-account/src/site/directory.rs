//! Runs in the cleanup process with its own read-only Keycloak client and database role.
use crate::events::keycloak::{request, url};

use serde::Deserialize;
use sqlx::PgPool;
use std::{env, time::Duration};
use uuid::Uuid;
type Result<T> = std::result::Result<T, &'static str>;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Member {
    id: Uuid,
    email: Option<String>,
    email_verified: bool,
    created_timestamp: i64,
    service_account_client_id: Option<String>,
    username: Option<String>,
}
#[derive(Deserialize)]
struct Token {
    access_token: String,
}
pub async fn reconcile(db: &PgPool) -> Result<()> {
    let issuer = url("OIDC_ISSUER")?;
    let mut origin = url("KEYCLOAK_PRIVATE_ORIGIN")?;
    let realm = issuer
        .path()
        .strip_prefix("/realms/")
        .ok_or("Invalid directory issuer")?;
    if origin.path() != "/"
        || realm.is_empty()
        || matches!(realm, "master" | "crbyok-staff")
        || !realm
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("Invalid directory realm");
    }
    let secret =
        env::var("DIRECTORY_CLIENT_SECRET").map_err(|_| "Missing directory credentials")?;
    let http = web_identity::http_builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| "Invalid HTTP settings")?;
    let token: Token = request(
        http.post(format!("{issuer}/protocol/openid-connect/token"))
            .form(&[
                ("client_id", "remote-directory"),
                ("client_secret", secret.as_str()),
                ("grant_type", "client_credentials"),
            ]),
    )
    .await?;
    origin.set_path(&format!("/admin/realms/{realm}/users"));
    let epoch = Uuid::new_v4();
    let mut tx = db.begin().await.map_err(|_| "Directory unavailable")?;
    let mut offset = 0;
    loop {
        let rows: Vec<Member> = request(
            http.get(origin.clone())
                .query(&[("first", offset), ("max", 100)])
                .bearer_auth(&token.access_token),
        )
        .await?;
        if rows.is_empty() {
            break;
        }
        offset += rows.len();
        for m in rows {
            if m.service_account_client_id.is_some()
                || m.username
                    .as_deref()
                    .is_some_and(|v| v.starts_with("service-account-") && !v.contains('@'))
            {
                continue;
            }
            let email = m.email.ok_or("Missing registration address")?;
            if !email.contains('@') || email.len() > 320 || m.created_timestamp <= 0 {
                return Err("Invalid directory profile");
            }
            sqlx::query("INSERT INTO site.members(issuer,subject,email,verified,registered,snapshot) VALUES($1,$2,$3,$4,to_timestamp($5/1000.0),$6)
      ON CONFLICT(issuer,subject) DO UPDATE SET email=excluded.email,verified=excluded.verified,snapshot=excluded.snapshot,missing_since=NULL")
      .bind(issuer.as_str()).bind(m.id.to_string()).bind(email).bind(m.email_verified).bind(m.created_timestamp as f64).bind(epoch).execute(&mut *tx).await.map_err(|_|"Directory write failed")?;
        }
    }
    // A missing page must never erase a sanction. Retain the subject tombstone.
    sqlx::query("UPDATE site.members SET missing_since=coalesce(missing_since,now()),email='',verified=false WHERE issuer=$1 AND snapshot<>$2").bind(issuer.as_str()).bind(epoch).execute(&mut *tx).await.map_err(|_|"Directory reconciliation failed")?;
    sqlx::query("UPDATE site.settings SET synced=now()")
        .execute(&mut *tx)
        .await
        .map_err(|_| "Directory checkpoint failed")?;
    tx.commit().await.map_err(|_| "Directory commit failed")
}
pub async fn run(url: String) {
    let pool = match PgPool::connect_lazy(&url) {
        Ok(p) => p,
        Err(_) => {
            eprintln!("Invalid directory database");
            return;
        }
    };
    if env::var_os("STAFF_ISSUER").is_some() {
        if env::var_os("STAFF_INVITE_SECRET").is_some() {
            tokio::spawn(super::invitations::run(pool.clone()));
        }
        tokio::spawn(crate::events::watch_staff(pool.clone()));
    }
    loop {
        if !matches!(
            tokio::time::timeout(Duration::from_secs(120), reconcile(&pool)).await,
            Ok(Ok(()))
        ) {
            eprintln!("Registration directory unavailable")
        }
        tokio::time::sleep(Duration::from_secs(60)).await
    }
}
