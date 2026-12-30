use std::time::Duration;

#[derive(Clone)]
pub struct Config {
    pub authority: Option<crate::authority::Authority>,
    pub origin: String,
    pub behind_local_proxy: bool,
    pub heartbeat: Duration,
    pub hello: Duration,
    pub write: Duration,
    pub idle: Duration,
    pub max_connections: usize,
    pub per_source: usize,
    pub per_device: usize,
}
impl Config {
    pub fn new(origin: &str) -> Result<Self, &'static str> {
        let uri: axum::http::Uri = origin.parse().map_err(|_| "invalid web origin")?;
        let scheme = uri.scheme_str().ok_or("missing scheme")?;
        let authority = uri.authority().ok_or("missing authority")?;
        if !(scheme == "https"
            || (scheme == "http"
                && matches!(uri.host(), Some("127.0.0.1" | "localhost" | "[::1]"))))
            || origin != format!("{scheme}://{authority}")
            || authority.as_str().contains('@')
        {
            return Err("invalid web origin");
        }
        Ok(Self {
            authority: None,
            origin: origin.into(),
            behind_local_proxy: false,
            heartbeat: Duration::from_secs(25),
            hello: Duration::from_secs(10),
            write: Duration::from_secs(5),
            idle: Duration::from_secs(900),
            max_connections: 2048,
            per_source: 64,
            per_device: 16,
        })
    }
}
