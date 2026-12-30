use futures_util::{SinkExt, StreamExt};
use remote_web_crypto::{
    device::{public, Device, Recovery, Role},
    generate_keypair, route, Handshake,
};
use serde_json::{json, Value};
use sqlx::{postgres::PgConnectOptions, PgPool};
use std::net::SocketAddr;
use tokio::{
    net::TcpListener,
    time::{timeout, Duration},
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};
use uuid::Uuid;
use web_account::{
    auth::Subject,
    revocation::Revoke,
    store::{Challenge, Enrollment, Machine, Store},
    tickets::Request,
};

async fn serve(app: axum::Router) -> SocketAddr {
    let sock = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = sock.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            sock,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap()
    });
    addr
}
type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
async fn recv(s: &mut Socket) -> Vec<u8> {
    timeout(Duration::from_secs(4), s.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_data()
        .to_vec()
}
async fn read(s: &mut Socket) -> Value {
    serde_json::from_slice(&recv(s).await).unwrap()
}
async fn send(s: &mut Socket, v: Value) {
    s.send(Message::text(v.to_string())).await.unwrap()
}
async fn forward(a: &mut Socket, b: &mut Socket, v: Vec<u8>) -> Vec<u8> {
    a.send(Message::binary(v)).await.unwrap();
    recv(b).await
}
fn enroll(c: Challenge, role: Role, seed: &[u8; 32]) -> (Device, Enrollment, Vec<u8>) {
    let kit = Recovery::create(*c.account_id.as_bytes(), c.epoch as u64, &[90; 32]);
    let (private, public_key) = generate_keypair().unwrap();
    let d = Device {
        role,
        trust: kit.trust(),
        signing: public(seed),
        id: *c.id.as_bytes(),
        noise: public_key.try_into().unwrap(),
    };
    let e = Enrollment {
        id: c.id,
        label: "Transport".to_owned(),
        epoch: c.epoch,
        root: d.trust.root,
        noise: d.noise,
        signing: d.signing,
        proof: kit.sign(&d).unwrap().to_vec(),
        response: d.respond(seed, &c.nonce).unwrap().to_vec(),
    };
    (d, e, private)
}
struct Pair {
    db: Store,
    account: SocketAddr,
    relay: SocketAddr,
    origin: &'static str,
    key: String,
    binding: Uuid,
    d: Device,
    b: Device,
    sk: Vec<u8>,
    bk: Vec<u8>,
    browser: Enrollment,
    s: web_account::store::Session,
    p: Socket,
}
async fn pair(credential: u8) -> Pair {
    let path = std::env::var("ACCOUNT_TEST_SOCKET").expect("use test-account-stack.sh transport");
    let db = Store::migrate(
        PgPool::connect_with(
            PgConnectOptions::new()
                .socket(path)
                .port(5453)
                .username("account_test")
                .database("postgres"),
        )
        .await
        .unwrap(),
    )
    .await
    .unwrap();
    let key = "ae".repeat(32);
    let account = serve(
        web_account::tickets::internal(db.clone(), &key)
            .unwrap()
            .merge(web_account::presence::router(db.clone())),
    )
    .await;
    let origin = "https://test.invalid";
    let mut cfg = web_relay::config::Config::new(origin).unwrap();
    cfg.authority = Some(web_relay::authority::Authority::new(account, key.clone()).unwrap());
    let relay = serve(web_relay::router(cfg, Default::default())).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let user = Subject {
        issuer: origin.into(),
        subject: Uuid::new_v4().to_string(),
        auth_time: now,
        expires: now + 300,
    };
    let (d, computer, sk) = enroll(
        db.pending(&user).await.unwrap(),
        Role::Desktop,
        &[credential + 2; 32],
    );
    let binding = computer.id;
    db.confirm(
        &user,
        &Machine {
            device: computer,
            credential: [credential; 32],
            revoke: [credential + 1; 32],
        },
    )
    .await
    .unwrap();
    let s = db
        .session(&db.login(&user, true).await.unwrap())
        .await
        .unwrap();
    let (b, browser, bk) = enroll(
        db.challenge(&s).await.unwrap(),
        Role::Browser,
        &[credential + 3; 32],
    );
    let s = db
        .session(&db.register(&s, &browser).await.unwrap())
        .await
        .unwrap();
    let (mut p, _) = connect_async(format!("ws://{account}/v1/presence"))
        .await
        .unwrap();
    let nonce = serde_json::from_value(read(&mut p).await["nonce"].clone()).unwrap();
    send(&mut p,json!({"id":binding,"credential":vec![credential;32],"response":d.respond(&[credential+2;32],&nonce).unwrap().to_vec(),"policy":1,"paused":false})).await;
    assert_eq!(read(&mut p).await["links"], json!([]));
    Pair {
        db,
        account,
        relay,
        origin,
        key,
        binding,
        d,
        b,
        sk,
        bk,
        browser,
        s,
        p,
    }
}
#[tokio::test]
async fn live_transport() {
    let Pair {
        db,
        account,
        relay,
        origin,
        key,
        binding,
        d,
        b,
        sk,
        bk,
        browser,
        s,
        mut p,
    } = pair(69).await;
    let c = db.challenge(&s).await.unwrap();
    let request = || Request {
        direct: false,
        challenge: c.id,
        response: b.respond(&[72; 32], &c.nonce).unwrap().to_vec(),
    };
    let id = db.connect(&s, binding, request()).await.unwrap();
    assert!(db.connect(&s, binding, request()).await.is_err());
    assert_eq!(db.claim(&s, id).await.unwrap(), json!({"pending":true}));
    let snap = read(&mut p).await;
    assert_eq!(snap["links"][0]["id"], json!(id));
    assert!(b.verify(&hex::decode(snap["links"][0]["proof"].as_str().unwrap()).unwrap()));
    let salt = [99; 32];
    let addr = route::address(&[71; 32], &salt);
    send(&mut p,json!({"action":"accept","id":id,"route":addr,"signature":d.respond(&[71;32],&route::commitment(id.as_bytes(),&addr)).unwrap().to_vec()})).await;
    let t = read(&mut p).await;
    let ticket = t["ticket"].as_str().unwrap();
    let endpoint = format!("http://{account}/internal/v1/relay");
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let consume = |owner: Option<[u8; 32]>, route: &str, ticket: &str| {
        http.post(&endpoint)
            .bearer_auth(&key)
            .json(&json!({"action":"consume","route":route,"owner":owner,"ticket":ticket}))
            .send()
    };
    for (owner, route) in [
        (None, addr.clone()),
        (Some(d.signing), "00".repeat(32)),
        (Some([0; 32]), addr.clone()),
    ] {
        assert!(!consume(owner, &route, ticket)
            .await
            .unwrap()
            .status()
            .is_success())
    }
    let (mut desk, _) = connect_async(format!("ws://{relay}/v1/desktop"))
        .await
        .unwrap();
    let (_, mut proof) =
        route::register(&[71; 32], &salt, &recv(&mut desk).await.try_into().unwrap());
    proof.extend(hex::decode(ticket).unwrap());
    desk.send(Message::binary(proof)).await.unwrap();
    assert_eq!(recv(&mut desk).await, addr.as_bytes());
    assert!(!consume(Some(d.signing), &addr, ticket)
        .await
        .unwrap()
        .status()
        .is_success());
    let claim = db.claim(&s, id).await.unwrap();
    assert!(d.verify(&hex::decode(claim["proof"].as_str().unwrap()).unwrap()));
    assert!(db.claim(&s, id).await.is_err());
    let mut req = format!("ws://{relay}/v1/browser")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert("origin", origin.parse().unwrap());
    let (mut web, _) = connect_async(req).await.unwrap();
    let ticket = claim["ticket"].as_str().unwrap();
    web.send(Message::text(addr.clone() + ticket))
        .await
        .unwrap();
    let ctx = b.prologue(&d, id.as_bytes(), 1).unwrap();
    let mut left = Handshake::new(true, &bk, &ctx).unwrap();
    let mut right = Handshake::new(false, &sk, &ctx).unwrap();
    right
        .read(&forward(&mut web, &mut desk, left.write(&[]).unwrap()).await)
        .unwrap();
    left.read(&forward(&mut desk, &mut web, right.write(&[]).unwrap()).await)
        .unwrap();
    right
        .read(&forward(&mut web, &mut desk, left.write(&[]).unwrap()).await)
        .unwrap();
    let mut receiver = left.finish(&d.noise).unwrap();
    let mut sender = right.finish(&b.noise).unwrap();
    let snapshot = br#"{"sessions":[],"read_only":true}"#;
    let data = forward(&mut desk, &mut web, sender.write(snapshot).unwrap()).await;
    assert_eq!(receiver.read(&data).unwrap(), snapshot);
    assert!(!consume(None, &addr, ticket)
        .await
        .unwrap()
        .status()
        .is_success());
    db.revoke(&s, Revoke::Browser(browser.id)).await.unwrap();
    assert!(!matches!(
        timeout(Duration::from_secs(2), web.next()).await.unwrap(),
        Some(Ok(Message::Binary(_)))
    ));
    assert_eq!(read(&mut p).await["links"], json!([]));
}

#[tokio::test]
async fn concurrent_consumption_expiration_and_revocation_between_peers() {
    let Pair {
        db,
        account,
        key,
        binding,
        d,
        b,
        s,
        mut p,
        ..
    } = pair(91).await;
    let other = pair(101).await;
    let endpoint = format!("http://{account}/internal/v1/relay");
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let call = |data: Value| http.post(&endpoint).bearer_auth(&key).json(&data).send();
    for case in 0..4u8 {
        let c = db.challenge(&s).await.unwrap();
        let request = || Request {
            direct: false,
            challenge: c.id,
            response: b.respond(&[94; 32], &c.nonce).unwrap().to_vec(),
        };
        assert!(db.connect(&s, other.binding, request()).await.is_err());
        let id = db.connect(&s, binding, request()).await.unwrap();
        assert!(db.claim(&other.s, id).await.is_err());
        let addr = route::address(&[93; 32], &[case; 32]);
        send(&mut p,json!({"action":"accept","id":id,"route":addr,"signature":d.respond(&[93;32],&route::commitment(id.as_bytes(),&addr)).unwrap().to_vec()})).await;
        let ticket = loop {
            let msg = read(&mut p).await;
            if let Some(t) = msg.get("ticket") {
                break t.clone();
            }
        };
        let spend =
            || call(json!({"action":"consume","owner":d.signing,"route":addr,"ticket":ticket}));
        if case == 0 {
            sqlx::query(
                "UPDATE tickets SET expires_at=now()-interval '1 second' WHERE connection_id=$1",
            )
            .bind(id)
            .execute(&db.0)
            .await
            .unwrap();
            assert_eq!(spend().await.unwrap().status(), 404);
            continue;
        }
        let (x, y) = tokio::join!(spend(), spend());
        let mut results = [x.unwrap().status().as_u16(), y.unwrap().status().as_u16()];
        results.sort();
        assert_eq!(results, [200, 404]);
        assert!(call(json!({"action":"ready","id":id}))
            .await
            .unwrap()
            .status()
            .is_success());
        let claim = db.claim(&s, id).await.unwrap();
        let join =
            || call(json!({"action":"consume","route":addr,"ticket":claim["ticket"],"owner":null}));
        match case {
            1 => {
                sqlx::query("UPDATE connections SET generation=generation-1 WHERE id=$1")
                    .bind(id)
                    .execute(&db.0)
                    .await
                    .unwrap();
            }
            2 => {
                sqlx::query("UPDATE connections SET policy_version=policy_version+1 WHERE id=$1")
                    .bind(id)
                    .execute(&db.0)
                    .await
                    .unwrap();
            }
            _ => db.revoke(&s, Revoke::Logout).await.unwrap(),
        }
        assert_eq!(join().await.unwrap().status(), 404);
        assert!(!call(json!({"action":"renew","id":id}))
            .await
            .unwrap()
            .status()
            .is_success());
    }
}

#[tokio::test]
async fn account_database_outage_stops_presence_and_refuses_authority() {
    let Pair {
        db,
        account,
        key,
        s,
        mut p,
        ..
    } = pair(111).await;
    let challenge = db.challenge(&s).await.unwrap();
    db.0.close().await;
    assert!(db.challenge(&s).await.is_err());
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let reply = http
        .post(format!("http://{account}/internal/v1/relay"))
        .bearer_auth(&key)
        .json(&json!({"action":"renew","id":challenge.id}))
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 503);
    timeout(Duration::from_secs(2), async {
        while let Some(Ok(message)) = p.next().await {
            if message.is_close() {
                break;
            }
            assert!(
                serde_json::from_slice::<Value>(&message.into_data()).unwrap()["links"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
        }
    })
    .await
    .unwrap();
}
