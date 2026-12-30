pub mod web_remote;
use remote_web_crypto::device::public;
use tokio::time::{sleep, timeout, Duration};
use uuid::Uuid;
use web_account::enrollment::Applicant;

#[tokio::test(flavor = "current_thread")]
async fn approval_is_local_to_the_current_generation() {
    std::env::set_var("WEB_BROWSER_APPROVAL", "1");
    timeout(Duration::from_secs(35), async {
        let h = web_remote::Harness::start().await;
        let second = h.second_computer().await;
        let db = &h.cloud.db;
        let s = db.session(&h.cloud.login().await).await.unwrap();
        let status = h.service.web_status().await.unwrap();
        let binding: Uuid = status.binding.unwrap().id.parse().unwrap();
        let browser = Uuid::new_v4();
        let submit = || {
            db.apply_browser(
                &s,
                binding,
                Applicant {
                    browser,
                    label: "Test".into(),
                    noise: [66; 32],
                    signing: public(&[56; 32]),
                },
            )
        };
        let pending = submit().await.unwrap();
        let row = loop {
            if let Some(r) = h
                .service
                .web_status()
                .await
                .unwrap()
                .browser_requests
                .into_iter()
                .next()
            {
                break r;
            }
            sleep(Duration::from_millis(80)).await;
        };
        assert_eq!(pending["id"], row.id);
        assert!(second
            .web_status()
            .await
            .unwrap()
            .browser_requests
            .is_empty());
        let input = control_api::WebBrowserDecision {
            id: row.id.clone(),
            code: row.code.clone(),
            generation: row.generation,
            approve: true,
        };
        assert!(second.decide_browser(input.clone()).await.is_err());
        assert!(h
            .service
            .decide_browser(control_api::WebBrowserDecision {
                code: String::new(),
                ..input.clone()
            })
            .await
            .is_err());
        h.service.shutdown().await;
        h.service.reconcile_on_startup().await;
        h.ready(&h.service).await;
        assert!(h.service.decide_browser(input).await.is_err());
        let id = Uuid::parse_str(&row.id).unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT state FROM browser_requests WHERE id=$1")
                .bind(id)
                .fetch_one(&db.0)
                .await
                .unwrap(),
            "expired"
        );
        assert!(db.finish_browser(&s, id, &[0; 64]).await.is_err());
        assert!(submit().await.is_ok());
        second.shutdown().await;
        h.service.shutdown().await;
    })
    .await
    .unwrap()
}
