use std::{env, net::SocketAddr};
use tokio_util::sync::CancellationToken;

async fn shutdown() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM");
        tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut cfg = web_relay::config::Config::new(&env::var("WEB_RELAY_ORIGIN")?)?;
    cfg.authority = Some(web_relay::authority::Authority::new(
        env::var("ACCOUNT_LISTEN")?.parse()?,
        env::var("RELAY_SECRET")?,
    )?);
    cfg.behind_local_proxy = env::var("WEB_RELAY_LOCAL_PROXY").is_ok_and(|v| v == "1");
    let port = env::var("WEB_RELAY_PORT")
        .unwrap_or_else(|_| "0".into())
        .parse::<u16>()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("{}", listener.local_addr()?);
    let stop = CancellationToken::new();
    let app = web_relay::router(cfg, stop.clone());
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown().await;
        stop.cancel()
    })
    .await?;
    Ok(())
}
