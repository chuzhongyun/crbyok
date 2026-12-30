//! Verifies registry ownership follows the transport actor rather than output subscriptions.

#[path = "support/fake_provider.rs"]
mod fake_provider;
#[path = "support/fixtures.rs"]
mod fixtures;

use std::{sync::Arc, time::Duration};

use crbyok_server::cursor::{
    conversation::TransportCommand,
    prompting::{PromptAssets, PromptCompiler},
    transport::TransportRegistry,
};

async fn registry() -> (tempfile::TempDir, TransportRegistry) {
    let (directory, store) = fixtures::temp_store().await;
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    (
        directory,
        TransportRegistry::new(
            store,
            Arc::new(fake_provider::FakeProvider::default()),
            PromptCompiler::new(assets),
        ),
    )
}

#[tokio::test]
async fn actor_exit_removes_the_matching_transport_and_allows_a_new_generation() {
    let (_directory, registry) = registry().await;
    let first = registry.get_or_create("lifecycle-request").await.unwrap();
    assert!(registry.local("lifecycle-request").await.is_some());

    first.command(TransportCommand::Disconnect).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if registry.local("lifecycle-request").await.is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    let second = registry.get_or_create("lifecycle-request").await.unwrap();
    assert_eq!(second.request_id(), "lifecycle-request");
    assert!(registry.local("lifecycle-request").await.is_some());
    second.command(TransportCommand::Disconnect).await.unwrap();
}

#[tokio::test]
async fn dropping_an_output_subscription_does_not_remove_the_transport() {
    let (_directory, registry) = registry().await;
    let handle = registry
        .get_or_create("subscription-request")
        .await
        .unwrap();
    let subscription = handle.subscribe();
    drop(subscription);

    tokio::time::sleep(Duration::from_millis(25)).await;
    assert!(registry.local("subscription-request").await.is_some());

    handle.command(TransportCommand::Disconnect).await.unwrap();
}

#[tokio::test]
async fn delayed_upstream_cleanup_cannot_remove_a_reused_request_id() {
    use crbyok_server::cursor::TransportRoute;
    let (_dir, reg) = registry().await;
    reg.mark_upstream("same").await;
    let TransportRoute::Upstream(first) = reg.wait_route("same").await else {
        panic!()
    };
    reg.finish_upstream("same".into(), first);
    tokio::time::timeout(Duration::from_secs(1), async {
        while reg.upstream("same").await {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    reg.mark_upstream("same").await;
    reg.finish_upstream("same".into(), first);
    tokio::task::yield_now().await;
    let TransportRoute::Upstream(next) = reg
        .wait_route_with_timeout("same", Duration::from_millis(100))
        .await
    else {
        panic!()
    };
    assert_ne!(first, next);
    reg.shutdown().await;
}
