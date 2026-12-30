mod common;
use common::Server;
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[tokio::test]
async fn frame_limit_includes_noise_tag() {
    let server = Server::start(|_| {}).await;
    let (mut a, mut b) = server.pair().await;
    let bytes = vec![1; 48 * 1024 + 16];
    a.send(Message::binary(bytes.clone())).await.unwrap();
    assert_eq!(common::next(&mut b).await.into_data().as_ref(), bytes);
    a.send(Message::binary(vec![2; 48 * 1024 + 17]))
        .await
        .unwrap();
    assert!(!matches!(b.next().await, Some(Ok(Message::Binary(_)))));
}
#[tokio::test]
async fn device_source_and_pending_registration_limits() {
    let server = Server::start(|cfg| {
        cfg.per_source = 2;
        cfg.per_device = 1;
        cfg.hello = Duration::from_millis(300)
    })
    .await;
    let (_active, _) = server.desktop(1).await;
    let (mut other, nonce) = server.challenge().await;
    let err = connect_async(format!("ws://{}/v1/desktop", server.addr))
        .await
        .unwrap_err();
    assert!(matches!(err,tokio_tungstenite::tungstenite::Error::Http(r) if r.status()==429));
    let (_, mut proof) = remote_web_crypto::route::register(&[7; 32], &[2; 32], &nonce);
    proof.extend([42u8; 32]);
    other.send(Message::binary(proof)).await.unwrap();
    assert!(!matches!(other.next().await, Some(Ok(Message::Text(_)))));
    let (mut idle, _) = server.challenge().await;
    assert!(!matches!(
        tokio::time::timeout(Duration::from_secs(1), idle.next())
            .await
            .unwrap(),
        Some(Ok(Message::Binary(_)))
    ));
}

#[tokio::test]
async fn proxy_mode_requires_exactly_one_ip_from_the_local_proxy() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let server = Server::start(|cfg| {
        cfg.behind_local_proxy = true;
        cfg.per_source = 1;
    })
    .await;
    let url = format!("ws://{}/v1/desktop", server.addr);
    assert!(connect_async(&url).await.is_err());
    let connect = |ip: &str| {
        let mut req = url.clone().into_client_request().unwrap();
        req.headers_mut().insert("x-real-ip", ip.parse().unwrap());
        connect_async(req)
    };
    let _one = connect("192.0.2.1").await.unwrap();
    assert!(connect("192.0.2.1").await.is_err());
    let _two = connect("192.0.2.2").await.unwrap();
    assert!(connect("192.0.2.3, 192.0.2.4").await.is_err());
}
