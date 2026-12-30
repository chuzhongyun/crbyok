//! Compare committed summaries with the pre-aggregation queries, including partial rebuilds.
#[path = "support/overview_reference.rs"]
mod reference;

use crbyok_server::{
    model::{NewLlmCall, ProviderType, Usage},
    storage::Store,
};

fn call(id: &str, hash: &str, provider: ProviderType) -> NewLlmCall {
    NewLlmCall {
        call_id: id.into(),
        run_id: id.into(),
        conversation_id: id.into(),
        provider_call_index: 0,
        model_hash: hash.into(),
        provider_type: provider,
        provider_url: "test".into(),
        request_type: provider,
        request_url: "test".into(),
        model_id: "m".into(),
        display_name: "M".into(),
        reasoning_effort: None,
        fast: false,
        message_count: 1,
        tool_count: 0,
        detailed: false,
    }
}
fn usage(n: u64) -> Usage {
    Usage {
        input_tokens: Some(n),
        cache_read_tokens: Some(4),
        cache_write_tokens: Some(2),
        output_tokens: Some(n + 1),
        ..Default::default()
    }
}
async fn compare(
    store: &Store,
    from: Option<i64>,
    to: Option<i64>,
    models: Option<&str>,
    width: Option<i64>,
) {
    let expected = reference::reference(store, from, to, models, width)
        .await
        .unwrap();
    let actual = store.overview(from, to, models, width).await.unwrap();
    assert_eq!(expected.metrics, actual.metrics);
    assert_eq!(expected.observed_models, actual.observed_models);
    assert_eq!(
        expected.token_usage_granularity,
        actual.token_usage_granularity
    );
    assert_eq!(
        expected.token_usage_series.len(),
        actual.token_usage_series.len()
    );
    for (a, b) in expected
        .token_usage_series
        .iter()
        .zip(actual.token_usage_series)
    {
        assert_eq!(a, &b);
    }
}
async fn all(store: &Store) {
    compare(store, None, None, None, None).await;
}
#[tokio::test]
async fn live_usage_status_and_recovery() {
    let s = Store::connect("sqlite::memory:").await.unwrap();
    all(&s).await;
    for (id, hash, kind, status) in [
        ("model-test-1", "a", ProviderType::Anthropic, "completed"),
        ("b", "b", ProviderType::OpenAiChat, "cancelled"),
        ("a", "a", ProviderType::Anthropic, "error"),
        ("c", "", ProviderType::OpenAiChat, "running"),
    ] {
        let c = call(id, hash, kind);
        s.start_llm_call(&c).await.unwrap();
        assert!(s.start_llm_call(&c).await.is_err());
        for n in [0, 3, 100, 9] {
            s.record_llm_usage(id, usage(n)).await.unwrap();
            all(&s).await;
        }
        if status != "running" {
            for result in [status, "completed"] {
                s.finish_llm_call(id, result, None, 20, None, None)
                    .await
                    .unwrap();
                all(&s).await;
            }
        }
    }
    s.recover_interrupted_runs().await.unwrap();
    all(&s).await;
    assert!(s.recover_interrupted_runs().await.unwrap().is_empty());
    s.clear_statistics_storage().await.unwrap();
    all(&s).await;
    s.clear_all_statistics_storage().await.unwrap();
    all(&s).await;
}

const BASE: i64 = 1709164800000; // 2024-02-29 00:00 UTC
const DAY: i64 = 86400000;
async fn seed(s: &Store) {
    sqlx::query("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<4100)
        INSERT INTO llm_calls(call_id,run_id,conversation_id,provider_call_index,model_hash,provider_type,provider_url,request_type,request_url,model_id,display_name,status,created_at_ms,message_count,tool_count,detailed,input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)
        SELECT 'c'||x,'r','c',x,CASE x%7 WHEN 0 THEN NULL WHEN 1 THEN '' ELSE 'm'||(x%7) END,'openai-chat','url',CASE x%2 WHEN 0 THEN 'anthropic' ELSE 'openai-chat' END,'','m'||x,'name'||x,CASE x%3 WHEN 0 THEN 'completed' WHEN 1 THEN 'running' ELSE 'error' END,?1+(x-30)*345679,1,0,0,x%23,2,1,x%13 FROM n").bind(BASE).execute(s.pool()).await.unwrap();
    s.reset_overview_summary().await.unwrap();
}
async fn ranges(s: &Store) {
    all(s).await;
    for (a, b, width) in [
        (-1, DAY + 1, None),
        (0, 3600000, None),
        (1, 3600001, Some(60000)),
        (13, 5 * DAY + 1, Some(5400000)),
        (-DAY, 15 * DAY, None),
        (10 * DAY, 11 * DAY, Some(60000)),
        (-DAY, 90 * DAY, Some(61555)),
        (-2 * DAY, 70 * DAY, None),
        (345679, 691358, None),
    ] {
        for models in [None, Some(r#"["m3","m4",""]"#)] {
            compare(s, Some(BASE + a), Some(BASE + b), models, width).await;
        }
    }
}
#[tokio::test]
async fn backfill_resume_edges_ttl_and_concurrent_mutations() {
    let temp = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", temp.path().join("db.sqlite3").display());
    let s = Store::connect(&url).await.unwrap();
    seed(&s).await;
    ranges(&s).await;
    assert!(!s.rebuild_overview_batch().await.unwrap());
    for id in ["c1", "c4096"] {
        s.record_llm_usage(id, usage(500)).await.unwrap();
        s.finish_llm_call(id, "cancelled", None, 10, None, None)
            .await
            .unwrap();
    }
    all(&s).await;
    s.pool().close().await;
    s.configuration_pool().close().await;
    let s = Store::connect(&url).await.unwrap();
    ranges(&s).await;
    let (batch, expiry) = tokio::join!(
        s.rebuild_overview_batch(),
        s.retention_pass(BASE + 365 * DAY + 1234567)
    );
    assert!(!batch.unwrap());
    assert!(expiry.unwrap().removed_call_summaries > 0);
    all(&s).await;
    s.start_llm_call(&call("new", "test", ProviderType::Anthropic))
        .await
        .unwrap();
    while !s.rebuild_overview_batch().await.unwrap() {
        all(&s).await;
    }
    ranges(&s).await;
    s.retention_pass(BASE + 369 * DAY + 9876).await.unwrap();
    ranges(&s).await;
    s.reset_overview_summary().await.unwrap();
    let (batch, clear) = tokio::join!(s.rebuild_overview_batch(), s.clear_all_statistics_storage());
    batch.unwrap();
    clear.unwrap();
    assert!(s.rebuild_overview_batch().await.unwrap());
    assert_eq!(
        s.overview(None, None, None, None)
            .await
            .unwrap()
            .metrics
            .llm_calls,
        0
    );
    all(&s).await;
}
#[tokio::test]
async fn randomized_usage_and_terminal_updates() {
    let s = Store::connect("sqlite::memory:").await.unwrap();
    seed(&s).await;
    let mut state = 19_u64;
    for i in 0..90 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let id = format!("c{}", 1 + (state >> 24) % 4100);
        if i % 2 == 0 {
            s.record_llm_usage(&id, usage(state % 99)).await.unwrap();
        } else {
            s.finish_llm_call(
                &id,
                if state % 3 == 0 { "completed" } else { "error" },
                None,
                1,
                None,
                None,
            )
            .await
            .unwrap();
        }
        if i % 20 == 0 {
            s.rebuild_overview_batch().await.unwrap();
        }
        if i % 7 == 0 {
            all(&s).await;
        }
    }
    all(&s).await;
}
#[tokio::test]
async fn latest_metadata_breaks_millisecond_ties_consistently() {
    let s = Store::connect("sqlite::memory:").await.unwrap();
    for id in ["z", "a"] {
        let mut c = call(id, "m", ProviderType::Anthropic);
        c.display_name = id.into();
        s.start_llm_call(&c).await.unwrap();
    }
    sqlx::query("UPDATE llm_calls SET created_at_ms=?")
        .bind(BASE)
        .execute(s.pool())
        .await
        .unwrap();
    s.reset_overview_summary().await.unwrap();
    loop {
        let data = s.overview(None, None, None, None).await.unwrap();
        assert_eq!(data.observed_models[0].display_name, "z");
        if s.rebuild_overview_batch().await.unwrap() {
            break;
        }
    }
}
