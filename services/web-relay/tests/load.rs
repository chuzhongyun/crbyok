//! Short local capacity sample. No configurable destinations or real identities.
#[path = "common/authority.rs"]
mod authority;
use futures_util::{SinkExt, StreamExt};
use remote_web_crypto::{generate_keypair, route::register, Handshake, Transport};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    net::SocketAddr,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{client::IntoClientRequest, Message},
    Connector, MaybeTlsStream, WebSocketStream,
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
struct Relay(Child, SocketAddr);
impl Drop for Relay {
    fn drop(&mut self) {
        if self.0.try_wait().unwrap().is_none() {
            self.0.kill().unwrap();
        }
        self.0.wait().unwrap();
    }
}
impl Relay {
    async fn start(origin: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_web-relay"))
            .env("WEB_RELAY_PORT", "0")
            .env("ACCOUNT_LISTEN", authority::start().await.to_string())
            .env("RELAY_SECRET", "aa".repeat(32))
            .env("WEB_RELAY_LOCAL_PROXY", "0")
            .env("WEB_RELAY_ORIGIN", origin)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let addr = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next()
            .unwrap()
            .unwrap()
            .parse::<SocketAddr>()
            .unwrap();
        assert!(addr.ip().is_loopback());
        Self(child, addr)
    }
    async fn stats(&self) -> HashMap<String, u64> {
        let mut s = TcpStream::connect(self.1).await.unwrap();
        s.write_all(b"GET /metrics HTTP/1.0\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        s.read_to_string(&mut response).await.unwrap();
        response
            .lines()
            .filter(|s| s.starts_with("web_relay_"))
            .map(|s| {
                let (k, v) = s.split_once(' ').unwrap();
                (k[10..].to_string(), v.parse().unwrap())
            })
            .collect()
    }
    fn resources(&self) -> (usize, usize) {
        let pid = self.0.id().to_string();
        let out = Command::new("ps")
            .args(["-o", "rss=", "-p", &pid])
            .output()
            .unwrap();
        assert!(out.status.success());
        let rss = String::from_utf8(out.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let fd = if let Ok(dir) = std::fs::read_dir(format!("/proc/{pid}/fd")) {
            dir.count()
        } else {
            let out = Command::new("lsof")
                .args(["-nP", "-p", &pid, "-Ff"])
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout)
                .unwrap()
                .lines()
                .filter(|s| {
                    s.strip_prefix('f')
                        .is_some_and(|n| n.parse::<usize>().is_ok())
                })
                .count()
        };
        (rss, fd)
    }
}
struct Site {
    origin: String,
    client: Connector,
    upstream: tokio::sync::watch::Sender<SocketAddr>,
}
impl Site {
    async fn start() -> (Self, Relay) {
        let tls = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("https://{}", tls.local_addr().unwrap());
        let relay = Relay::start(&origin).await;
        let (upstream, rx) = tokio::sync::watch::channel(relay.1);
        let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.cert.der().clone()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let client = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let server = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.cert.der().clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der())
                    .into(),
            )
            .unwrap();
        let accept = tokio_rustls::TlsAcceptor::from(Arc::new(server));
        tokio::spawn(async move {
            while let Ok((s, _)) = tls.accept().await {
                let addr = *rx.borrow();
                let accept = accept.clone();
                tokio::spawn(async move {
                    let mut s = accept.accept(s).await.unwrap();
                    let mut r = TcpStream::connect(addr).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut s, &mut r).await;
                });
            }
        });
        (
            Self {
                origin,
                client: Connector::Rustls(Arc::new(client)),
                upstream,
            },
            relay,
        )
    }
    async fn socket(&self, kind: &str) -> Socket {
        let mut req = format!("wss://{}/v1/{kind}", &self.origin[8..])
            .into_client_request()
            .unwrap();
        if kind == "browser" {
            req.headers_mut()
                .insert("origin", self.origin.parse().unwrap());
        }
        connect_async_tls_with_config(req, None, true, Some(self.client.clone()))
            .await
            .unwrap()
            .0
    }
    async fn desktop(&self, id: u8) -> (Socket, String) {
        let mut s = self.socket("desktop").await;
        let challenge = receive(&mut s).await;
        let (route, mut proof) = register(
            &[id; 32],
            &[id; 32],
            challenge.as_slice().try_into().unwrap(),
        );
        proof.extend([42u8; 32]);
        s.send(Message::binary(proof)).await.unwrap();
        assert_eq!(receive(&mut s).await, route.as_bytes());
        (s, route)
    }
    async fn pair(&self, id: u8) -> Pair {
        let (mut a, route) = self.desktop(id).await;
        let mut b = self.socket("browser").await;
        b.send(Message::text(route.clone() + &"2a".repeat(32)))
            .await
            .unwrap();
        assert_eq!(forward(&mut b, &mut a, vec![42]).await, [42]);
        let (x, px) = generate_keypair().unwrap();
        let (y, py) = generate_keypair().unwrap();
        let mut left = Handshake::new(true, &x, route.as_bytes()).unwrap();
        let mut right = Handshake::new(false, &y, route.as_bytes()).unwrap();
        right
            .read(&forward(&mut a, &mut b, left.write(&[]).unwrap()).await)
            .unwrap();
        left.read(&forward(&mut b, &mut a, right.write(&[]).unwrap()).await)
            .unwrap();
        right
            .read(&forward(&mut a, &mut b, left.write(&[]).unwrap()).await)
            .unwrap();
        Pair(a, b, left.finish(&py).unwrap(), right.finish(&px).unwrap())
    }
}
async fn receive(s: &mut Socket) -> Vec<u8> {
    loop {
        let msg = s.next().await.unwrap().unwrap();
        if msg.is_ping() {
            s.flush().await.unwrap();
            continue;
        }
        return msg.into_data().to_vec();
    }
}
async fn forward(a: &mut Socket, b: &mut Socket, data: Vec<u8>) -> Vec<u8> {
    a.send(Message::binary(data)).await.unwrap();
    receive(b).await
}
struct Pair(Socket, Socket, Transport, Transport);
impl Pair {
    async fn turn(&mut self) -> u128 {
        let now = Instant::now();
        let Self(a, b, left, right) = self;
        let req = forward(a, b, left.write(&[3; 1024]).unwrap()).await;
        assert_eq!(right.read(&req).unwrap(), [3; 1024]);
        let reply = forward(b, a, right.write(&[7; 4096]).unwrap()).await;
        assert_eq!(left.read(&reply).unwrap(), [7; 4096]);
        now.elapsed().as_micros()
    }
    async fn stop_during_bulk(self) -> u128 {
        let Self(a, mut b, left, mut right) = self;
        let decoder = Arc::new(parking_lot::Mutex::new(left));
        let encoder = decoder.clone();
        let (mut tx, mut rx) = a.split();
        let writer = tokio::spawn(async move {
            for _ in 0..512 {
                let frame = encoder.lock().write(&[9; 48 * 1024]).unwrap();
                if tx.send(Message::binary(frame)).await.is_err() {
                    break;
                }
            }
        });
        assert_eq!(right.read(&receive(&mut b).await).unwrap().len(), 48 * 1024);
        sleep(Duration::from_millis(60)).await;
        assert!(!writer.is_finished());
        let start = Instant::now();
        b.send(Message::binary(right.write(b"stop").unwrap()))
            .await
            .unwrap();
        let result = timeout(Duration::from_secs(2), rx.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let elapsed = start.elapsed().as_micros();
        assert_eq!(decoder.lock().read(&result.into_data()).unwrap(), b"stop");
        writer.abort();
        elapsed
    }
}
fn count(name: &str, default: u8, max: u8) -> u8 {
    let n = std::env::var(name).map_or(default, |v| v.parse().unwrap());
    assert!((1..=max).contains(&n));
    n
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bounded_loopback_wss_sample() {
    timeout(Duration::from_secs(50), sample())
        .await
        .expect("bounded local load");
}
async fn sample() {
    let idle = count("WEB_LOAD_IDLE", 2, 16);
    let active = count("WEB_LOAD_ACTIVE", 1, 6);
    let rounds = count("WEB_LOAD_ROUNDS", 20, 100);
    let (site, relay) = Site::start().await;
    let base = relay.resources();
    let mut waiting = vec![];
    for n in 0..idle {
        waiting.push(site.desktop(n + 1).await);
    }
    let mut pairs = vec![];
    for n in 0..active {
        pairs.push(site.pair(64 + n).await);
    }
    let busy = relay.resources();
    let metrics = relay.stats().await;
    assert_eq!(metrics["connections"], u64::from(idle + 2 * active));
    let start = Instant::now();
    let mut last = metrics["bytes_total"];
    let mut stamp = start;
    let mut peak = 0.0_f64;
    let mut latency = vec![];
    for _ in 0..rounds {
        latency.extend(futures_util::future::join_all(pairs.iter_mut().map(Pair::turn)).await);
        sleep(Duration::from_millis(100)).await;
        let bytes = relay.stats().await["bytes_total"];
        peak = peak.max((bytes - last) as f64 / stamp.elapsed().as_secs_f64());
        last = bytes;
        stamp = Instant::now();
    }
    let elapsed = start.elapsed().as_secs_f64();
    let rate = (last - metrics["bytes_total"]) as f64 / elapsed;
    latency.sort_unstable();
    let p95 = latency[latency.len() * 95 / 100];
    let stop = pairs.pop().unwrap().stop_during_bulk().await;
    drop(pairs);
    drop(waiting);
    let drained = timeout(Duration::from_secs(5), async {
        loop {
            let m = relay.stats().await;
            if m["connections"] == 0 && m["routes"] == 0 && m["in_flight"] == 0 {
                break m;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let after = relay.resources();
    assert!(after.1 <= base.1 + 1);
    let mut interrupted = site.pair(64).await;
    drop(relay);
    assert!(!matches!(
        interrupted.0.next().await,
        Some(Ok(Message::Binary(_)))
    ));
    let now = Instant::now();
    let replacement = Relay::start(&site.origin).await;
    site.upstream.send(replacement.1).unwrap();
    site.pair(64).await.turn().await;
    println!("SAMPLE idle={idle} active={active} rounds={rounds} msg_s={:.1} out_B_s={rate:.1} peak_B_s={peak:.1} MiB_active_hour={:.2} rss_KiB_fd={base:?}/{busy:?}/{after:?} peak_in_flight={} p95_us={p95} stop_us={stop} recovery_ms={} final_routes=0 final_connections=0 final_in_flight=0",latency.len()as f64*2./elapsed,rate*3600./f64::from(active)/1048576.,drained["in_flight_peak"],now.elapsed().as_millis());
}
