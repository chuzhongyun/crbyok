use super::*;
use crate::auth::Failure;
use crate::login::{self, retry, Callback, QueryResult};
pub(super) struct Flow {
    pending: Pending,
    account: Option<Uuid>,
    remember: bool,
    recovery: bool,
    action: Option<(Uuid, Vec<u8>, IdentityAction)>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Login {
    remember: Option<bool>,
    locale: Option<Locale>,
}
#[derive(Deserialize)]
enum Locale {
    #[serde(rename = "zh-CN")]
    Chinese,
    #[serde(rename = "en")]
    English,
}
fn entry_url(url: &str, path: &str, locale: Option<Locale>) -> Result<String> {
    let mut url = url::Url::parse(url).map_err(|_| Error::Unavailable)?;
    let endpoint = match path {
        "/auth/login" | "/auth/restore" => "auth",
        "/auth/register" => "registrations",
        "/auth/recover" => "forgot-credentials",
        _ => return Err(Error::Forbidden),
    };
    let prefix = url.path().strip_suffix("/auth").ok_or(Error::Unavailable)?;
    url.set_path(&format!("{prefix}/{endpoint}"));
    url.query_pairs_mut().append_pair(
        "ui_locales",
        match locale {
            Some(Locale::English) => "en",
            _ => "zh-CN",
        },
    );
    Ok(url.into())
}
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum IdentityAction {
    Password,
    AddOtp,
    Email,
    Reauthenticate,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct IdentityInput {
    action: IdentityAction,
    locale: Locale,
}
pub(super) async fn identity_action(
    State(api): App,
    h: HeaderMap,
    Json(input): Json<IdentityInput>,
) -> Result<Response> {
    let directory = Directory {
        flows: api.flows.clone(),
        origin: api.config.origin.clone(),
        issuer: api.config.issuer.clone(),
        db: api.db.clone(),
    };
    let s = directory.session(&h, true).await?;
    if !matches!(input.action, IdentityAction::Reauthenticate) && !s.recent {
        return Err(Error::Forbidden);
    }
    let mut tx = api.db.0.begin().await?;
    crate::store::lock(
        &mut tx,
        &s,
        !matches!(input.action, IdentityAction::Reauthenticate),
    )
    .await?;
    tx.commit().await?;
    let key = cookie(&h, FLOW)?;
    let (url, pending) = api.provider.start();
    let mut url = url::Url::parse(&entry_url(&url, "/auth/login", Some(input.locale))?)
        .map_err(|_| Error::Invalid)?;
    let action = match input.action {
        IdentityAction::Password => Some("UPDATE_PASSWORD"),
        IdentityAction::AddOtp => Some("CONFIGURE_TOTP"),
        IdentityAction::Email => Some("UPDATE_EMAIL"),
        IdentityAction::Reauthenticate => None,
    };
    if let Some(value) = action {
        url.query_pairs_mut().append_pair("kc_action", value);
    }
    api.flows.start(
        key,
        url.as_str(),
        Flow {
            pending,
            account: Some(s.account_id),
            remember: s.remembered,
            recovery: false,
            action: Some((s.account_id, s.digest, input.action)),
        },
    )?;
    Ok(Json(json!({"url":url.as_str()})).into_response())
}
pub(super) async fn prepare(State(api): App, h: HeaderMap) -> Result<Response> {
    login::prepare(&api.flows, &h, &api.config.origin, FLOW)
}
pub(super) async fn login(
    State(api): App,
    h: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Query(input): Query<Login>,
) -> Result<Response> {
    let Ok(key) = cookie(&h, FLOW) else {
        return Ok(retry(&format!(
            "/#start:{}",
            uri.path_and_query().ok_or(Error::Invalid)?
        )));
    };
    let account = if let Ok(token) = cookie(&h, COOKIE) {
        match api.db.session(token).await {
            Ok(s) => Some(s.account_id),
            Err(Error::Unauthorized) => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let (url, pending) = api.provider.start();
    let url = entry_url(&url, uri.path(), input.locale)?;
    if let Err(e) = api.flows.start(
        key,
        &url,
        Flow {
            pending,
            account,
            remember: input.remember.unwrap_or_default(),
            recovery: uri.path() == "/auth/restore",
            action: None,
        },
    ) {
        return match e {
            Error::Limit => Ok(retry("/#login-limit")),
            e => Err(e),
        };
    }
    Ok(Redirect::to(&url).into_response())
}
pub(super) async fn callback(
    State(api): App,
    h: HeaderMap,
    query: QueryResult,
) -> Result<Response> {
    const EXPIRED: &str = "/#login-required";
    let (Ok(key), Some(cb)) = (cookie(&h, FLOW), Callback::parse(query, &api.config.issuer)) else {
        return Ok(retry(EXPIRED));
    };
    let Some((flow, gate)) = api.flows.take(key, &cb.state) else {
        return Ok(retry(EXPIRED));
    };
    let Some(code) = cb.code else {
        return Ok(retry(if flow.action.is_some() {
            "/account/security#identity-return"
        } else {
            EXPIRED
        }));
    };
    let (subject, email) = match api.provider.finish_web(flow.pending, &cb.state, code).await {
        Ok(pair) => pair,
        Err(Failure::StrongLoginRequired) => return Ok(retry("/#verify-again")),
        Err(Failure::InvalidState) => return Ok(retry(EXPIRED)),
        Err(_) => return Ok(retry("/#login-failed")),
    };
    let mut commit = gate.lock().await;
    if commit.closed {
        return Ok(retry(EXPIRED));
    }
    let identity = digest(subject.subject.as_bytes());
    let generation = flow.action.as_ref().map(|(_, digest, _)| digest.clone());
    if let Some(winner) = commit.winners.get(&generation) {
        return Ok(retry(
            if *winner == identity && flow.action.is_none() && !flow.recovery {
                "/#login-complete"
            } else {
                "/#login-conflict"
            },
        ));
    }
    let active = if let Ok(token) = cookie(&h, COOKIE) {
        match api.db.session(token).await {
            Ok(s) => Some(s.account_id),
            Err(Error::Unauthorized) => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    if let Some(account) = flow.account.or(active) {
        let same:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM accounts WHERE id=$1 AND issuer=$2 AND subject=$3 AND state<>'deleted')").bind(account).bind(&subject.issuer).bind(&subject.subject).fetch_one(&api.db.0).await?;
        if !same || active != Some(account) {
            return Ok(retry("/#login-conflict"));
        }
        if flow.action.is_none() && !flow.recovery {
            return Ok(retry("/"));
        }
    }
    let result: Result<Response> = async {
        if let Some((account, original_session, action)) = flow.action {

            // A provider redirect is not evidence of a credential change. Only
            // the authenticated event feed invalidates trust. Never replace a
            // session on return from an action that can invalidate it.
            if !matches!(action, IdentityAction::Reauthenticate) {
                let r = Redirect::to("/account/security#identity-return").into_response();

                return Ok(r);
            }
            let current = api.db.session(cookie(&h, COOKIE)?).await?;
            if current.account_id != account || current.digest != original_session {
                return Err(Error::Forbidden);
            }
            let mut tx = api.db.0.begin().await?;
            crate::store::lock(&mut tx, &current, false).await?;
            let token = hex::encode(random()?);
            sqlx::query("DELETE FROM challenges WHERE session_digest=$1")
                .bind(&current.digest)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE browser_requests SET state='cancelled' WHERE session_digest=$1 AND state IN ('pending','approved')").bind(&current.digest).execute(&mut *tx).await?;
            sqlx::query("UPDATE web_sessions SET id_digest=$2,auth_time=$3 WHERE id_digest=$1 RETURNING public_ref").bind(&current.digest).bind(digest(token.as_bytes())).bind(subject.auth_time).fetch_one(&mut *tx).await?;
            crate::store::audit(&mut tx, account, "reauthenticated", None).await?;
            tx.commit().await?;
            let mut r = Redirect::to("/account/").into_response();

            set_cookie(&mut r, COOKIE, &token, flow.remember.then_some(30 * 86400))?;
            return Ok(r);
        }
        if let Some(r) = crate::site::cases::restricted(&api, &subject).await? {

            return Ok(r);
        }
        if flow.recovery {
            let dest = match api.db.recover_empty(&subject).await {
                Ok(()) => "/#restored",
                Err(Error::Missing | Error::Forbidden) => "/#recovery-required",
                Err(e) => return Err(e),
            };
            let r = Redirect::to(dest).into_response();

            return Ok(r);
        }
        let token = match api
            .db
            .login_web(&subject, flow.remember, Some(&email))
            .await
        {
            Ok(token) => token,
            Err(Error::Forbidden) => {
                let policy: bool =
                    sqlx::query_scalar("SELECT coalesce(site.permitted($1,$2,$3,true),false)")
                        .bind(subject.issuer)
                        .bind(subject.subject)
                        .bind(subject.auth_time)
                        .fetch_one(&api.db.0)
                        .await?;
                let r = Redirect::to(if policy {
                    "/#recovery-required"
                } else {
                    "/#site-restricted"
                })
                .into_response();

                return Ok(r);
            }
            Err(e) => return Err(e),
        };
        let mut r = Redirect::to("/").into_response();

        set_cookie(&mut r, COOKIE, &token, flow.remember.then_some(30 * 86400))?;
        Ok(r)
    }
    .await;
    match result {
        Ok(r) => {
            if r.headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|v| v.as_bytes().starts_with(COOKIE.as_bytes()))
            {
                commit.winners.insert(generation, identity);
            }
            Ok(r)
        }
        Err(Error::Forbidden | Error::Unauthorized | Error::Missing | Error::Conflict) => {
            Ok(retry(EXPIRED))
        }
        Err(_) => Ok(retry("/#login-failed")),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    #[test]
    fn identity_entries_preserve_oidc_parameters() {
        let original = "https://id.example/realms/crbyok/protocol/openid-connect/auth?state=abc&nonce=def&code_challenge=ghi&code_challenge_method=S256&redirect_uri=https%3A%2F%2Fremote.example%2Fauth%2Fcallback&response_type=code&prompt=login";
        let original = url::Url::parse(original).unwrap();
        for (path, endpoint) in [
            ("login", "auth"),
            ("register", "registrations"),
            ("recover", "forgot-credentials"),
        ] {
            for (locale, expected) in [
                (None, "zh-CN"),
                (Some(Locale::Chinese), "zh-CN"),
                (Some(Locale::English), "en"),
            ] {
                let result = url::Url::parse(
                    &entry_url(original.as_str(), &format!("/auth/{path}"), locale).unwrap(),
                )
                .unwrap();
                assert_eq!(
                    result.path(),
                    format!("/realms/crbyok/protocol/openid-connect/{endpoint}")
                );
                assert_eq!(result.origin(), original.origin());
                let pairs: HashMap<_, _> = result.query_pairs().collect();
                for (key, value) in original.query_pairs() {
                    assert_eq!(pairs.get(&key), Some(&value));
                }
                assert_eq!(pairs.get("ui_locales").unwrap(), expected);
            }
        }
        assert!(entry_url(original.as_str(), "/auth/other", None).is_err());
    }
}
