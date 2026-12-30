mod common;
use common::{next, Server};
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

#[tokio::test]
async fn only_the_correct_route_receives_frames() {
    let server = Server::start(|_| {}).await;
    let (mut a, mut b) = server.pair().await;
    let (mut c, id) = server.desktop(9).await;
    let mut d = server.browser(&id).await;
    b.send(Message::binary(vec![1])).await.unwrap();
    d.send(Message::binary(vec![2])).await.unwrap();
    assert_eq!(next(&mut c).await.into_data().as_ref(), [2]);
    assert_eq!(next(&mut a).await.into_data().as_ref(), [1]);
    let mut duplicate = server.browser(&id).await;
    let mut unknown = server.browser(&"0".repeat(64)).await;
    assert_eq!(next(&mut duplicate).await, next(&mut unknown).await);
}

#[tokio::test]
async fn challenge_is_single_use_and_bound_to_salt() {
    let server = Server::start(|_| {}).await;
    let (mut a, nonce) = server.challenge().await;
    let (_, mut proof) = remote_web_crypto::route::register(&[2; 32], &[3; 32], &nonce);
    proof.extend([42u8; 32]);
    a.send(Message::binary(proof.clone())).await.unwrap();
    assert!(next(&mut a).await.is_text());
    let (mut b, _) = server.challenge().await;
    b.send(Message::binary(proof)).await.unwrap();
    assert!(!matches!(b.next().await, Some(Ok(Message::Text(_)))));
    let (mut c, nonce) = server.challenge().await;
    let (_, mut changed) = remote_web_crypto::route::register(&[2; 32], &[3; 32], &nonce);
    changed.extend([42u8; 32]);
    changed[32] ^= 1;
    c.send(Message::binary(changed)).await.unwrap();
    assert!(!matches!(c.next().await, Some(Ok(Message::Text(_)))));
}

#[tokio::test]
async fn origin_and_role_are_separate() {
    let server = Server::start(|_| {}).await;
    for (role, origin) in [
        ("browser", None),
        ("browser", Some("https://untrusted.example")),
        ("desktop", Some(common::ORIGIN)),
    ] {
        let mut req = format!("ws://{}/v1/{role}", server.addr)
            .into_client_request()
            .unwrap();
        if let Some(value) = origin {
            req.headers_mut().insert("origin", value.parse().unwrap());
        }
        let err = connect_async(req).await.unwrap_err();
        assert!(matches!(err,tokio_tungstenite::tungstenite::Error::Http(r) if r.status()==403));
    }
}

#[tokio::test]
async fn legacy_or_invalid_ticket_cannot_claim_route() {
    let server = Server::start(|_| {}).await;
    let (mut old, nonce) = server.challenge().await;
    let (_, proof) = remote_web_crypto::route::register(&[7; 32], &[2; 32], &nonce);
    old.send(Message::binary(proof)).await.unwrap();
    assert!(!matches!(old.next().await, Some(Ok(Message::Text(_)))));
    let (mut d, id) = server.desktop(2).await;
    for input in [id.clone(), id.clone() + &"ab".repeat(32)] {
        let mut req = format!("ws://{}/v1/browser", server.addr)
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("origin", common::ORIGIN.parse().unwrap());
        let (mut ws, _) = connect_async(req).await.unwrap();
        ws.send(Message::text(input)).await.unwrap();
        assert_eq!(next(&mut ws).await.to_text().unwrap(), "unavailable");
    }
    let mut valid = server.browser(&id).await;
    valid.send(Message::binary(vec![9])).await.unwrap();
    assert_eq!(next(&mut d).await.into_data().as_ref(), [9]);
}
