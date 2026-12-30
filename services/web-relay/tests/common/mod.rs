mod authority;
use futures_util::{SinkExt, StreamExt};
use remote_web_crypto::route::register;
use std::{net::SocketAddr, time::Duration};
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
    MaybeTlsStream, WebSocketStream,
};
use tokio_util::sync::CancellationToken;
use web_relay::config::Config;

pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
pub const ORIGIN: &str = "https://control.example.test";
pub struct Server {
    pub addr: SocketAddr,
    pub stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}
impl Server {
    pub async fn start(configure: impl FnOnce(&mut Config)) -> Self {
        let mut cfg = Config::new(ORIGIN).unwrap();
        cfg.authority = Some(
            web_relay::authority::Authority::new(authority::start().await, "aa".repeat(32))
                .unwrap(),
        );
        configure(&mut cfg);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = CancellationToken::new();
        let app = web_relay::router(cfg, stop.clone());
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap()
        });
        Self { addr, stop, task }
    }
    pub async fn challenge(&self) -> (Socket, [u8; 32]) {
        let (mut socket, _) = connect_async(format!("ws://{}/v1/desktop", self.addr))
            .await
            .unwrap();
        let nonce = next(&mut socket)
            .await
            .into_data()
            .as_ref()
            .try_into()
            .unwrap();
        (socket, nonce)
    }
    pub async fn desktop(&self, salt: u8) -> (Socket, String) {
        let (mut socket, challenge) = self.challenge().await;
        let (id, mut proof) = register(&[7; 32], &[salt; 32], &challenge);
        proof.extend([42u8; 32]);
        socket.send(Message::Binary(proof.into())).await.unwrap();
        assert_eq!(next(&mut socket).await.to_text().unwrap(), id);
        (socket, id)
    }
    pub async fn browser(&self, id: &str) -> Socket {
        let mut req = format!("ws://{}/v1/browser", self.addr)
            .into_client_request()
            .unwrap();
        req.headers_mut().insert("origin", ORIGIN.parse().unwrap());
        let (mut ws, _) = connect_async(req).await.unwrap();
        ws.send(Message::Text((id.to_owned() + &"2a".repeat(32)).into()))
            .await
            .unwrap();
        ws
    }
    pub async fn pair(&self) -> (Socket, Socket) {
        let (mut desktop, id) = self.desktop(2).await;
        let mut browser = self.browser(&id).await;
        // As with Noise, the browser sends the first frame after claiming the route.
        browser.send(Message::binary(vec![42])).await.unwrap();
        assert_eq!(next(&mut desktop).await.into_data().as_ref(), [42]);
        (desktop, browser)
    }
}
pub async fn next(s: &mut Socket) -> Message {
    timeout(Duration::from_secs(3), s.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}
