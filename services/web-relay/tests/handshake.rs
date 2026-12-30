use futures_util::{SinkExt, StreamExt};
mod common;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn relay_transfers_binary_frames_between_two_connections() {
    let server = common::Server::start(|_| {}).await;
    let (mut first, mut second) = server.pair().await;
    let payload = vec![0x83, 0x01, 0xf2, 0x44];
    first
        .send(Message::Binary(payload.clone().into()))
        .await
        .unwrap();
    let received = second.next().await.unwrap().unwrap();
    assert_eq!(received.into_data().as_ref(), payload.as_slice());
    drop(server);
}

#[tokio::test]
async fn slow_reader_does_not_block_reverse_control_traffic() {
    use std::{sync::Arc, time::Duration};
    use tokio::sync::Notify;

    let server = common::Server::start(|_| {}).await;
    let (first, mut second) = server.pair().await;
    let (mut first_tx, mut first_rx) = first.split();
    let started = Arc::new(Notify::new());
    let sent = started.clone();
    let writer = tokio::spawn(async move {
        let data = vec![3u8; 48 * 1024];
        for index in 0..4096 {
            if first_tx
                .send(Message::Binary(data.clone().into()))
                .await
                .is_err()
            {
                break;
            }
            if index == 3 {
                sent.notify_one();
            }
        }
    });
    tokio::time::timeout(Duration::from_secs(3), started.notified())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(!writer.is_finished(), "test must create a slow receiver");
    second
        .send(Message::Binary(vec![9, 8, 7].into()))
        .await
        .unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(2), first_rx.next())
        .await
        .expect("reverse control must not wait for slow reader")
        .unwrap()
        .unwrap();
    assert_eq!(reply.into_data().as_ref(), &[9, 8, 7]);
    writer.abort();
    drop(server);
}
