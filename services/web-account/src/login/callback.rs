use axum::extract::{rejection::QueryRejection, Query};
use serde::Deserialize;
pub type QueryResult = Result<Query<Callback>, QueryRejection>;
#[derive(Deserialize)]
pub struct Callback {
    pub state: String,
    pub code: Option<String>,
    pub error: Option<String>,
    iss: Option<String>,
}

impl Callback {
    pub fn parse(query: QueryResult, issuer: &str) -> Option<Self> {
        let Query(cb) = query.ok()?;
        if cb.state.is_empty()
            || cb.iss.as_deref().is_some_and(|v| v != issuer)
            || !matches!((&cb.code,&cb.error),(Some(v),None)|(None,Some(v)) if !v.is_empty())
        {
            return None;
        }
        Some(cb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_callback() {
        for (args, valid) in [
            ("state=a&code=b", true),
            ("state=a&error=cancelled", true),
            ("state=a&code=b&iss=other", false),
            ("code=b", false),
            ("state=a&code=", false),
            ("state=a&code=b&error=x", false),
            ("state=a&state=b&code=c", false),
            ("state=a&code=b&code=c", false),
            ("state=a", false),
        ] {
            let uri = format!("/?{args}").parse().unwrap();
            assert_eq!(
                Callback::parse(Query::try_from_uri(&uri), "issuer").is_some(),
                valid
            );
        }
    }
}
