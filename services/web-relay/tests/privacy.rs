mod common;
use common::{next, Server};
use futures_util::SinkExt;
use remote_web_crypto::{generate_keypair, Handshake};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn encrypted_marker_is_absent_from_relay_frames_errors_and_metrics() {
    let server = Server::start(|_| {}).await;
    let (mut a, mut b) = server.pair().await;
    let (sk, pk) = generate_keypair().unwrap();
    let (peer_sk, peer_pk) = generate_keypair().unwrap();
    let mut left = Handshake::new(true, &sk, b"privacy").unwrap();
    let mut right = Handshake::new(false, &peer_sk, b"privacy").unwrap();
    right.read(&left.write(&[]).unwrap()).unwrap();
    left.read(&right.write(&[]).unwrap()).unwrap();
    right.read(&left.write(&[]).unwrap()).unwrap();
    let mut sender = left.finish(&peer_pk).unwrap();
    let mut receiver = right.finish(&pk).unwrap();
    let marker = "private-workspace-8b772f0e/never-log-this-secret";
    let frame = sender.write(marker.as_bytes()).unwrap();
    a.send(Message::binary(frame.clone())).await.unwrap();
    let forwarded = next(&mut b).await.into_data();
    assert_eq!(forwarded.as_ref(), frame);
    assert!(!String::from_utf8_lossy(&forwarded).contains(marker));
    assert_eq!(receiver.read(&forwarded).unwrap(), marker.as_bytes());
    let err = next(&mut server.browser(marker).await).await;
    assert_eq!(err.to_text().unwrap(), "unavailable");
    let mut stream = tokio::net::TcpStream::connect(server.addr).await.unwrap();
    stream
        .write_all(b"GET /metrics HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut report = String::new();
    stream.read_to_string(&mut report).await.unwrap();
    assert!(report.contains("web_relay_pairs_total 1"));
    assert!(report.contains("web_relay_in_flight 0\n"));
    assert!(report.contains("web_relay_in_flight_peak 1\n"));
    assert!(!report.contains(marker));
}
