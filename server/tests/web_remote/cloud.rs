//! Isolated PostgreSQL and identities for the TLS integration harness. Only the
//! test process can mint a synthetic session. No fixture HTTP login endpoint.
use crbyok_server::{
    remote::access::WebGrant,
    secrets::{MemoryVault, SecretVault},
    storage::{Store, WebBinding},
};
use remote_web_crypto::{
    device::{public, Device, Recovery, Role},
    generate_keypair,
};
use serde_json::{json, Value};
use sqlx::{postgres::PgConnectOptions, PgPool};
use std::{
    net::SocketAddr,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::time::{sleep, Duration};
use uuid::Uuid;
use web_account::{
    auth::Subject,
    store::{Challenge, Enrollment, Machine, Session},
    tickets::Request,
};
struct Database(tempfile::TempDir);
impl Drop for Database {
    fn drop(&mut self) {
        let _ = Command::new("pg_ctl")
            .arg("-D")
            .arg(self.0.path().join("pg"))
            .args(["-m", "fast", "-w", "stop"])
            .stdout(Stdio::null())
            .status();
    }
}
pub struct Cloud {
    pub db: web_account::store::Store,
    pub addr: SocketAddr,
    pub key: String,
    pub user: Subject,
    pub origin: String,
    _database: Database,
}
pub struct Credentials {
    pub session: Session,
    pub device: Device,
    seed: [u8; 32],
}
fn make(c: Challenge, role: Role, noise: [u8; 32], seed: &[u8; 32]) -> (Device, Enrollment) {
    let kit = Recovery::create(*c.account_id.as_bytes(), c.epoch as u64, &[99; 32]);
    let d = Device {
        trust: kit.trust(),
        role,
        id: *c.id.as_bytes(),
        noise,
        signing: public(seed),
    };
    let input = Enrollment {
        id: c.id,
        label: "Synthetic".into(),
        epoch: c.epoch,
        root: d.trust.root,
        noise,
        signing: d.signing,
        proof: kit.sign(&d).unwrap().to_vec(),
        response: d.respond(seed, &c.nonce).unwrap().to_vec(),
    };
    (d, input)
}
fn random() -> [u8; 32] {
    let mut data = [0; 32];
    getrandom::fill(&mut data).unwrap();
    data
}
impl Cloud {
    pub async fn new(origin: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("cr-web-")
            .tempdir_in("/tmp")
            .unwrap();
        let data = dir.path().join("pg");
        assert!(Command::new("initdb")
            .arg("-D")
            .arg(&data)
            .args([
                "-U",
                "account_test",
                "--no-locale",
                "--encoding=UTF8",
                "--auth-local=trust",
                "--auth-host=reject"
            ])
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success());
        assert!(Command::new("pg_ctl")
            .arg("-D")
            .arg(data)
            .arg("-l")
            .arg(dir.path().join("log"))
            .args([
                "-o",
                &format!("-c listen_addresses='' -k {} -p 5453", dir.path().display()),
                "-w",
                "start"
            ])
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success());
        let database = Database(dir);
        let pool = PgPool::connect_with(
            PgConnectOptions::new()
                .socket(database.0.path())
                .port(5453)
                .username("account_test")
                .database("postgres"),
        )
        .await
        .unwrap();
        let db = web_account::store::Store::migrate(pool).await.unwrap();
        let key = hex::encode(random());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = web_account::tickets::internal(db.clone(), &key).unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        Self {
            db,
            key,
            addr,
            user: Subject {
                issuer: format!("{origin}/realms/crbyok"),
                subject: "fixture".into(),
                auth_time: now,
                expires: now + 3600,
            },
            origin: origin.into(),
            _database: database,
        }
    }
    pub async fn login(&self) -> String {
        self.db.login(&self.user, true).await.unwrap()
    }
    pub async fn recovery(&self) -> Vec<u8> {
        let c = self.db.pending(&self.user).await.unwrap();
        Recovery::create(*c.account_id.as_bytes(), c.epoch as u64, &[99; 32])
            .export()
            .to_vec()
    }
    pub async fn bind(&self, store: &Store, vault: &MemoryVault, root: &str, label: &str) {
        let (sk, pk) = generate_keypair().unwrap();
        let (seed, credential, revoke) = (random(), random(), random());
        let c = self.db.pending(&self.user).await.unwrap();
        let account = c.account_id.to_string();
        let id = c.id.to_string();
        let (_, mut device) = make(c, Role::Desktop, pk.clone().try_into().unwrap(), &seed);
        device.label = label.to_string();
        let b = WebBinding {
            id: id.clone(),
            account,
            issuer: self.user.issuer.clone(),
            origin: self.origin.clone(),
            label: label.into(),
            desktop: hex::encode(&pk),
            root: device.root,
            epoch: 1,
            proof: device.proof.clone(),
            state: "pending".into(),
            grant: WebGrant {
                roots: [root.to_owned()].into(),
                ..Default::default()
            },
            version: 1,
        };
        store.begin_web_binding(&b).await.unwrap();
        vault
            .set(
                &format!("remote/web_account_v1/{id}"),
                &json!({"signing":seed,"noise":sk,"public":pk,"credential":credential}).to_string(),
            )
            .unwrap();
        vault
            .set(&format!("remote/web_revoke_v1/{id}"), &hex::encode(revoke))
            .unwrap();
        self.db
            .confirm(
                &self.user,
                &Machine {
                    device,
                    credential,
                    revoke,
                },
            )
            .await
            .unwrap();
        store.confirm_web_binding(&id).await.unwrap();
    }
    pub async fn register(&self, sk: &[u8]) -> Credentials {
        let s = self.db.session(&self.login().await).await.unwrap();
        let seed = random();
        let public =
            curve25519_dalek::montgomery::MontgomeryPoint::mul_base_clamped(sk.try_into().unwrap())
                .to_bytes();
        let (device, input) = make(
            self.db.challenge(&s).await.unwrap(),
            Role::Browser,
            public,
            &seed,
        );
        let session = self
            .db
            .session(&self.db.register(&s, &input).await.unwrap())
            .await
            .unwrap();
        Credentials {
            session,
            device,
            seed,
        }
    }
    pub async fn ticket(&self, creds: &Credentials, binding: Uuid) -> Value {
        let s = &creds.session;
        let c = self.db.challenge(s).await.unwrap();
        let request = Request {
            direct: false,
            challenge: c.id,
            response: creds
                .device
                .respond(&creds.seed, &c.nonce)
                .unwrap()
                .to_vec(),
        };
        let id = self.db.connect(s, binding, request).await.unwrap();
        for _ in 0..80 {
            let claim = self.db.claim(s, id).await.unwrap();
            if claim["pending"] != true {
                return claim;
            }
            sleep(Duration::from_millis(60)).await;
        }
        panic!("browser ticket timeout")
    }
}
