mod common;
use common::{next, Server};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn replacing_a_lease_closes_old_pair_without_removing_new_registration() {
    let server = Server::start(|_| {}).await;
    let (mut a, mut b) = server.pair().await;
    a.send(Message::binary(vec![1])).await.unwrap();
    assert_eq!(next(&mut b).await.into_data().as_ref(), [1]);
    let (mut fresh, id) = server.desktop(2).await;
    assert!(!matches!(a.next().await, Some(Ok(Message::Binary(_)))));
    let mut peer = server.browser(&id).await;
    peer.send(Message::binary(vec![2])).await.unwrap();
    assert_eq!(next(&mut fresh).await.into_data().as_ref(), [2]);
    server.stop.cancel();
    assert!(!matches!(fresh.next().await, Some(Ok(Message::Binary(_)))));
    let restarted = Server::start(|_| {}).await;
    assert_eq!(restarted.desktop(2).await.1, id);
}

#[tokio::test]
async fn heartbeat_renews_then_recovers_unresponsive_desktop() {
    let server = Server::start(|cfg| cfg.heartbeat = Duration::from_millis(80)).await;
    let (mut desktop, id) = server.desktop(3).await;
    for _ in 0..4 {
        let Message::Ping(_) = next(&mut desktop).await else {
            panic!("missing ping")
        };
        desktop.flush().await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        next(&mut server.browser(&id).await)
            .await
            .to_text()
            .unwrap(),
        "unavailable"
    );
    assert_eq!(server.desktop(3).await.1, id);
}
