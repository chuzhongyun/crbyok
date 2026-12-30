//! Isolated Playwright fixture. Synthetic credentials are returned only to
//! the parent over stdio. No test-only authentication route is mounted.
#[path = "../tests/web_remote/mod.rs"]
pub mod web_remote;
use std::io::{self, BufRead};
#[tokio::main]
async fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../apps/web-remote/dist");
    assert!(dir.join("index.html").is_file());
    let mode = std::env::args().nth(1).unwrap_or_default();
    let mut h = web_remote::Harness::scenario(Some(dir), &mode).await;
    let extra = if mode == "dual" {
        Some(h.second_computer().await)
    } else {
        None
    };
    let mut second = false;
    println!("{}", h.origin);
    for line in io::stdin().lock().lines() {
        let cmd = line.unwrap();
        let service = if second {
            extra.as_ref().unwrap()
        } else {
            &h.service
        };
        match cmd.as_str() {
            "switch" => {
                second = !second;
                println!("ok")
            }
            "approvals" => {
                let status = service.web_status().await.unwrap();
                println!(
                    "{}",
                    serde_json::to_string(&status.browser_requests).unwrap()
                )
            }
            "approve" | "reject" => {
                let r = service
                    .web_status()
                    .await
                    .unwrap()
                    .browser_requests
                    .into_iter()
                    .next()
                    .unwrap();
                service
                    .decide_browser(control_api::WebBrowserDecision {
                        id: r.id,
                        generation: r.generation,
                        code: r.code,
                        approve: cmd == "approve",
                    })
                    .await
                    .unwrap();
                println!("ok");
            }
            "revoke-grant" => {
                let g = service
                    .web_status()
                    .await
                    .unwrap()
                    .browser_grants
                    .into_iter()
                    .next()
                    .unwrap();
                service.revoke_browser_grant(g.id).await.unwrap();
                println!("ok");
            }
            "other" => {
                let subject = web_account::auth::Subject {
                    issuer: h.cloud.user.issuer.clone(),
                    subject: "unrelated".into(),
                    auth_time: h.cloud.user.auth_time,
                    expires: h.cloud.user.expires,
                };
                println!("{}", h.cloud.db.login(&subject, true).await.unwrap())
            }
            "login" => println!("{}", h.cloud.login().await),
            "recovery" => println!("{}", hex::encode(h.cloud.recovery().await)),
            "read" | "write" => {
                h.policy(service, cmd == "write").await;
                println!("ok")
            }
            "count" => println!(
                "{}",
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM browsers WHERE revoked_at IS NULL"
                )
                .fetch_one(&h.cloud.db.0)
                .await
                .unwrap()
            ),
            "actions" => println!(
                "{}",
                serde_json::to_string(&*h.actions.lock().unwrap()).unwrap()
            ),
            "gateway" => {
                h.restart_gateway().await;
                println!("ok")
            }
            "restart" => {
                service.shutdown().await;
                service.reconcile_on_startup().await;
                h.ready(service).await;
                println!("ok")
            }
            "revoke" => {
                let session = h
                    .cloud
                    .register(&remote_web_crypto::generate_keypair().unwrap().0)
                    .await
                    .session;
                let id = service
                    .web_status()
                    .await
                    .unwrap()
                    .binding
                    .unwrap()
                    .id
                    .parse()
                    .unwrap();
                h.cloud
                    .db
                    .revoke(&session, web_account::revocation::Revoke::Computer(id))
                    .await
                    .unwrap();
                println!("ok")
            }
            "disconnect" => {
                service.disconnect_browser(None).await;
                println!("ok")
            }
            _ => panic!("unexpected fixture command"),
        }
    }
    if let Some(service) = extra {
        service.shutdown().await
    }
    h.service.shutdown().await;
}
