use super::{Event, Result};
use reqwest::{Client, RequestBuilder, Url};
use serde::{de::DeserializeOwned, Deserialize};
use std::{
    env,
    time::{Duration, Instant},
};

pub struct Reader {
    pub issuer: Url,
    origin: Url,
    secret: String,
    client: Client,
    token: Option<(String, Instant)>,
}
pub(crate) fn url(name: &str) -> Result<Url> {
    let u =
        Url::parse(&env::var(name).map_err(|_| "missing origin")?).map_err(|_| "invalid origin")?;
    if !(u.scheme() == "https" || (u.scheme() == "http" && u.host_str() == Some("127.0.0.1")))
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err("unsafe identity endpoint");
    }
    Ok(u)
}
pub(crate) async fn request<T: DeserializeOwned>(req: RequestBuilder) -> Result<T> {
    let mut r = req.send().await.map_err(|_| "provider unavailable")?;
    if !r.status().is_success() {
        return Err("provider rejected request");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|_| "incomplete response")? {
        if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
            return Err("oversized identity response");
        }
        bytes.extend_from_slice(&chunk)
    }
    serde_json::from_slice(&bytes).map_err(|_| "unexpected provider response")
}
impl Reader {
    pub fn configure() -> Result<Self> {
        Self::for_realm(false)
    }
    pub(super) fn for_realm(staff: bool) -> Result<Self> {
        let issuer = url(if staff { "STAFF_ISSUER" } else { "OIDC_ISSUER" })?;
        if staff != (issuer.path() == "/realms/crbyok-staff") {
            return Err("Unexpected realm");
        }
        let origin = url("KEYCLOAK_PRIVATE_ORIGIN")?;
        let realm = issuer
            .path()
            .strip_prefix("/realms/")
            .ok_or("missing realm")?;
        if origin.path() != "/"
            || realm == "master"
            || realm.is_empty()
            || !realm
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err("invalid event realm");
        }
        let secret = env::var(if staff {
            "STAFF_EVENT_SECRET"
        } else {
            "EVENT_CLIENT_SECRET"
        })
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or("missing event credential")?;
        Ok(Self {
            issuer,
            origin,
            secret,
            token: None,
            client: web_identity::http_builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(7))
                .build()
                .map_err(|_| "invalid HTTP settings")?,
        })
    }
    pub(super) async fn page(
        &mut self,
        admin: bool,
        from: i64,
        first: usize,
    ) -> Result<Vec<Event>> {
        let now = Instant::now();
        if !matches!(&self.token,Some((_,expires)) if *expires>now) {
            #[derive(Deserialize)]
            struct Token {
                access_token: String,
                expires_in: u64,
            }
            let t: Token = request(
                self.client
                    .post(format!("{}/protocol/openid-connect/token", self.issuer))
                    .form(&[
                        ("client_id", "remote-events"),
                        ("client_secret", self.secret.as_str()),
                        ("grant_type", "client_credentials"),
                    ]),
            )
            .await?;
            self.token = Some((
                t.access_token,
                now + Duration::from_secs(t.expires_in.saturating_sub(20).min(3600)),
            ));
        }
        let mut url = self.origin.clone();
        let source = if admin { "admin-events" } else { "events" };
        url.set_path(&format!("/admin{}/{source}", self.issuer.path()));
        let response = request(
            self.client
                .get(url)
                .query(&[
                    ("first", first.to_string()),
                    ("max", "100".into()),
                    ("dateFrom", from.to_string()),
                ])
                .bearer_auth(&self.token.as_ref().unwrap().0),
        )
        .await;
        if response.is_err() {
            self.token = None
        }
        response
    }
}
