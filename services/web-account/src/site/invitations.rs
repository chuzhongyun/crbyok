//! Only creates new identities in the staff realm. Never attaches an invitation to an existing email.
use crate::events::keycloak::{request, url};
use serde_json::json;
use sqlx::PgPool;
use std::{env, time::Duration};
use uuid::Uuid;
type Result<T> = std::result::Result<T, &'static str>;
#[derive(serde::Deserialize)]
struct Token {
    access_token: String,
}
#[derive(serde::Deserialize)]
struct NewUser {
    id: Uuid,
    email: String,
    username: String,
}
async fn process(db: &PgPool) -> Result<()> {
    let issuer = url("STAFF_ISSUER")?;
    let mut origin = url("KEYCLOAK_PRIVATE_ORIGIN")?;
    if issuer.path() != "/realms/crbyok-staff" || origin.path() != "/" {
        return Err("Invalid staff endpoint");
    }
    let secret = env::var("STAFF_INVITE_SECRET").map_err(|_| "Invalid staff client")?;
    let http = web_identity::http_builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| "Invalid HTTP settings")?;
    let mut tx = db.begin().await.map_err(|_| "Queue unavailable")?;
    let Some((id,email,prior,remaining))=sqlx::query_as::<_,(Uuid,String,Option<String>,i32)>("SELECT ref,email,subject,floor(extract(epoch FROM expires_at-now()))::int FROM site.invites WHERE NOT consumed AND NOT delivered AND next_attempt<=now() AND expires_at>now()+interval '30 seconds' ORDER BY created LIMIT 1 FOR UPDATE SKIP LOCKED").fetch_optional(&mut *tx).await.map_err(|_|"Queue read failed")? else{return Ok(())};
    sqlx::query("UPDATE site.invites SET next_attempt=now()+interval '60 seconds' WHERE ref=$1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|_| "Queue unavailable")?;
    tx.commit().await.map_err(|_| "Queue unavailable")?;
    let token: Token = request(
        http.post(format!("{issuer}/protocol/openid-connect/token"))
            .form(&[
                ("client_id", "staff-invites"),
                ("client_secret", secret.as_str()),
                ("grant_type", "client_credentials"),
            ]),
    )
    .await?;
    origin.set_path("/admin/realms/crbyok-staff/users");
    let username = format!("staff-{id}");
    let auth = |req: reqwest::RequestBuilder| req.bearer_auth(&token.access_token);
    if prior.is_none() {
        let r=auth(http.post(origin.clone())).json(&json!({"username":username,"email":email,"enabled":true,"emailVerified":false,"firstName":"Site","lastName":"Staff","requiredActions":["VERIFY_EMAIL","UPDATE_PASSWORD","CONFIGURE_TOTP"]})).send().await.map_err(|_|"Creation unavailable")?;
        if !matches!(r.status().as_u16(), 201 | 409) {
            return Err("Staff creation failed");
        }
    }
    let users: Vec<NewUser> = request(
        auth(http.get(origin.clone())).query(&[("username", username.as_str()), ("exact", "true")]),
    )
    .await?;
    let [user] = users.as_slice() else {
        return Err("Unexpected staff subject");
    };
    if user.username != username
        || user.email.to_lowercase() != email.to_lowercase()
        || prior.is_some_and(|v| v != user.id.to_string())
    {
        return Err("Staff identity mismatch");
    }
    origin.set_path(&format!(
        "/admin/realms/crbyok-staff/users/{}/execute-actions-email",
        user.id
    ));
    let r = auth(http.put(origin))
        .query(&[("lifespan", remaining)])
        .json(&["VERIFY_EMAIL", "UPDATE_PASSWORD", "CONFIGURE_TOTP"])
        .send()
        .await
        .map_err(|_| "Invitation unavailable")?;
    if r.status() != reqwest::StatusCode::NO_CONTENT {
        return Err("Invitation failed");
    }
    let mut tx = db.begin().await.map_err(|_| "Queue unavailable")?;
    sqlx::query("UPDATE site.invites SET issuer=$1,subject=$2,delivered=true WHERE ref=$3")
        .bind(issuer.as_str())
        .bind(user.id.to_string())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|_| "Invitation pending")?;
    tx.commit().await.map_err(|_| "Invitation pending")
}
pub async fn run(db: PgPool) {
    loop {
        if process(&db).await.is_err() {
            eprintln!("Staff invitation pending")
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
