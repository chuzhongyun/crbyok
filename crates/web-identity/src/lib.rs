//! OIDC authorization code flow for both the confidential web client and public desktop client.
use openidconnect::{
    core::{CoreAuthPrompt, CoreAuthenticationFlow, CoreClient, CoreProviderMetadata},
    reqwest, AccessToken, AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointMaybeSet,
    EndpointNotSet, EndpointSet, IssuerUrl, Nonce, OAuth2TokenResponse, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type Client = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

#[derive(Clone)]
pub struct Provider {
    client: Client,
    keys: openidconnect::core::CoreJsonWebKeySet,
    http: reqwest::Client,
}

pub struct Pending {
    state: CsrfToken,
    nonce: Nonce,
    verifier: PkceCodeVerifier,
    created: Instant,
}

impl Pending {
    pub fn matches_state(&self, state: &str) -> bool {
        self.state.secret() == state
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Subject {
    pub issuer: String,
    pub subject: String,
    pub auth_time: i64,
    pub expires: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Configuration,
    InvalidState,
    Exchange,
    InvalidToken,
    StrongLoginRequired,
}

fn valid_origin(url: &url::Url) -> bool {
    (url.scheme() == "https" || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1")))
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.query().is_none()
}
impl Provider {
    pub async fn discover(
        issuer: String,
        id: String,
        secret: Option<String>,
        callback: String,
    ) -> Result<Self, Failure> {
        let issuer = IssuerUrl::new(issuer).map_err(|_| Failure::Configuration)?;
        let callback = RedirectUrl::new(callback).map_err(|_| Failure::Configuration)?;
        if !valid_origin(issuer.url()) || !valid_origin(callback.url()) {
            return Err(Failure::Configuration);
        }
        let http = http_builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| Failure::Configuration)?;
        let provider = CoreProviderMetadata::discover_async(issuer.clone(), &http)
            .await
            .map_err(|_| Failure::Configuration)?;
        let origin = issuer.url().origin();
        if provider.authorization_endpoint().url().origin() != origin
            || provider
                .token_endpoint()
                .is_none_or(|t| t.url().origin() != origin)
            || provider.jwks_uri().url().origin() != origin
        {
            return Err(Failure::Configuration);
        }
        let keys = provider.jwks().clone();
        let client = CoreClient::from_provider_metadata(
            provider,
            ClientId::new(id),
            secret.map(ClientSecret::new),
        )
        .set_redirect_uri(callback);
        Ok(Self { client, http, keys })
    }

    pub fn start(&self) -> (String, Pending) {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state, nonce) = self
            .client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("email".into()))
            .add_prompt(CoreAuthPrompt::Login)
            .set_pkce_challenge(challenge)
            .url();
        (
            url.into(),
            Pending {
                state,
                nonce,
                verifier,
                created: Instant::now(),
            },
        )
    }

    // Consuming Pending ensures the state and PKCE verifier cannot be reused.
    pub async fn finish(
        &self,
        pending: Pending,
        state: &str,
        code: String,
    ) -> Result<Subject, Failure> {
        self.exchange(pending, state, code)
            .await
            .map(|(subject, _)| subject)
    }

    pub async fn exchange(
        &self,
        pending: Pending,
        state: &str,
        code: String,
    ) -> Result<(Subject, AccessToken), Failure> {
        self.verified_exchange(pending, state, code)
            .await
            .map(|(s, t, _)| (s, t))
    }
    pub async fn finish_web(
        &self,
        pending: Pending,
        state: &str,
        code: String,
    ) -> Result<(Subject, String), Failure> {
        let (s, _, email) = self.verified_exchange(pending, state, code).await?;
        Ok((
            s,
            email
                .filter(|v| !v.is_empty())
                .ok_or(Failure::InvalidToken)?,
        ))
    }
    async fn verified_exchange(
        &self,
        pending: Pending,
        state: &str,
        code: String,
    ) -> Result<(Subject, AccessToken, Option<String>), Failure> {
        if pending.created.elapsed() >= Duration::from_secs(300)
            || !pending.matches_state(state)
            || code.is_empty()
        {
            return Err(Failure::InvalidState);
        }
        let response = self
            .client
            .exchange_code(AuthorizationCode::new(code))
            .map_err(|_| Failure::Configuration)?
            .set_pkce_verifier(pending.verifier)
            .request_async(&self.http)
            .await
            .map_err(|_| Failure::Exchange)?;
        let verifier = self.client.id_token_verifier();
        let claims = response
            .id_token()
            .ok_or(Failure::InvalidToken)?
            .claims(&verifier, &pending.nonce)
            .map_err(|_| Failure::InvalidToken)?;
        let auth_time = claims
            .auth_time()
            .ok_or(Failure::StrongLoginRequired)?
            .timestamp();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Failure::InvalidToken)?
            .as_secs() as i64;
        if claims.email_verified() != Some(true)
            || !(now - 300..=now + 30).contains(&auth_time)
            || !claims.auth_method_refs().is_some_and(|methods| {
                ["pwd", "otp"]
                    .iter()
                    .all(|m| methods.iter().any(|v| v.as_str() == *m))
            })
        {
            return Err(Failure::StrongLoginRequired);
        }
        Ok((
            Subject {
                issuer: claims.issuer().as_str().to_owned(),
                subject: claims.subject().as_str().to_owned(),
                auth_time,
                expires: claims.expiration().timestamp(),
            },
            response.access_token().clone(),
            claims.email().map(|email| email.as_str().to_owned()),
        ))
    }
}

// Keycloak can omit AMR in introspection responses. Always authenticate the
// original signed access token before reading its authentication methods.
impl Provider {
    pub fn access_claims<T: serde::de::DeserializeOwned>(&self, token: &str) -> Option<T> {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD as b64, Engine};
        use openidconnect::{core::CoreJwsSigningAlgorithm, JsonWebKey};
        let (message, signature) = token.rsplit_once('.')?;
        let (header, payload) = message.split_once('.')?;
        let header: serde_json::Value = serde_json::from_slice(&b64.decode(header).ok()?).ok()?;
        if header["alg"] != "RS256" || header.get("crit").is_some() {
            return None;
        }
        let kid = header["kid"].as_str()?;
        let key = self
            .keys
            .keys()
            .iter()
            .find(|k| k.key_id().is_some_and(|id| id.as_str() == kid))?;
        key.verify_signature(
            &CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
            message.as_bytes(),
            &b64.decode(signature).ok()?,
        )
        .ok()?;
        serde_json::from_slice(&b64.decode(payload).ok()?).ok()
    }
}

// Only built by the isolated Keycloak/Nginx suite. Production uses the default trust roots.
pub fn http_builder() -> reqwest::ClientBuilder {
    let client = reqwest::Client::builder();
    #[cfg(feature = "isolated-test-ca")]
    if let Some(path) = std::env::var_os("ISOLATED_WEB_CA") {
        let pem = std::fs::read(path).expect("isolated CA");
        return client.add_root_certificate(reqwest::Certificate::from_pem(&pem).expect("PEM"));
    }
    client
}
