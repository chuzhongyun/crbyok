//! Browser binding is shared by tabs. An OIDC request is identified by its own state.
mod attempts;
mod callback;
use crate::{
    api::{cookie, set_cookie},
    random, Error, Result,
};
pub(crate) use attempts::Attempts;
use axum::{
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
pub(crate) use callback::{Callback, QueryResult};

pub fn prepare<T>(
    flows: &Attempts<T>,
    h: &HeaderMap,
    origin: &str,
    name: &str,
) -> Result<Response> {
    if h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(origin) {
        return Err(Error::Forbidden);
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    let receipt = h
        .get("x-login-receipt")
        .map(|v| v.to_str().map_err(|_| Error::Invalid))
        .transpose()?;
    let state = match cookie(h, name) {
        Ok(key) => {
            if let Some(id) = receipt.filter(|v| *v != "request") {
                flows.confirm(id, key)?;
            }
            "ready"
        }
        Err(_) => {
            if receipt.is_some_and(|v| v != "request") {
                return Err(Error::Conflict);
            }
            let key = hex::encode(random()?);
            if receipt.is_some() {
                response
                    .headers_mut()
                    .insert("x-login-receipt", flows.receipt(&key)?.parse().unwrap());
            }
            set_cookie(&mut response, name, &key, Some(900))?;
            "created"
        }
    };
    response
        .headers_mut()
        .insert("x-login-binding", state.parse().unwrap());
    Ok(response)
}

pub fn retry(path: &str) -> Response {
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        Redirect::to(path),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lockless_receipt_bound_to_cookie_and_consumed_once() {
        let flows = Attempts::<()>::new(5);
        let mut h = HeaderMap::new();
        let origin = "https://site.test";
        assert!(prepare(&flows, &h, origin, "binding").is_err());
        h.insert(header::ORIGIN, origin.parse().unwrap());
        h.insert("x-login-receipt", "request".parse().unwrap());
        let a = prepare(&flows, &h, origin, "binding").unwrap();
        let b = prepare(&flows, &h, origin, "binding").unwrap();
        h.insert(
            header::COOKIE,
            b.headers()[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .parse()
                .unwrap(),
        );
        h.insert("x-login-receipt", a.headers()["x-login-receipt"].clone());
        assert!(matches!(
            prepare(&flows, &h, origin, "binding"),
            Err(Error::Conflict)
        ));
        h.insert("x-login-receipt", b.headers()["x-login-receipt"].clone());
        let verified = prepare(&flows, &h, origin, "binding").unwrap();
        assert_eq!(verified.headers()["x-login-binding"], "ready");
        assert!(!verified.headers().contains_key(header::SET_COOKIE));
        assert!(matches!(
            prepare(&flows, &h, origin, "binding"),
            Err(Error::Conflict)
        ));
    }
}
