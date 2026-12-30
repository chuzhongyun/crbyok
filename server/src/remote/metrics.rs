//! Enriches remote chat turns with latency, token count, and throughput (`tok/s`)
//! aggregated from CR BYOK's local `runtime.sqlite3` (`runs` + `llm_calls`).
use std::collections::HashMap;

use remote_protocol::LinkTurnMetrics;
use sqlx::Row;

use crate::storage::Store;

/// Looks up turn-level duration and token metrics keyed by Cursor `request_id`.
pub async fn fetch_turn_metrics_by_request_id(
    store: &Store,
    request_ids: &[String],
) -> HashMap<String, LinkTurnMetrics> {
    let mut unique: Vec<&str> = Vec::new();
    for id in request_ids {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !unique.contains(&trimmed) {
            unique.push(trimmed);
        }
    }
    if unique.is_empty() {
        return HashMap::new();
    }

    let mut out = HashMap::new();
    // Query in safe SQLite bind-parameter chunks.
    for chunk in unique.chunks(64) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT r.cursor_request_id AS req_id, \
                    COALESCE(NULLIF(SUM(COALESCE(c.duration_ms, 0)), 0), MAX(r.updated_at_ms - r.created_at_ms)) AS duration_ms, \
                    SUM(COALESCE(c.output_tokens, 0)) AS output_tokens, \
                    SUM(COALESCE(c.total_tokens, 0)) AS total_tokens \
             FROM runs r \
             LEFT JOIN llm_calls c ON c.run_id = r.run_id \
             WHERE r.cursor_request_id IN ({placeholders}) \
             GROUP BY r.cursor_request_id"
        );
        let mut query = sqlx::query(&sql);
        for req_id in chunk {
            query = query.bind(*req_id);
        }
        let Ok(rows) = query.fetch_all(&store.pool).await else {
            continue;
        };
        for row in rows {
            let Ok(req_id) = row.try_get::<String, _>("req_id") else {
                continue;
            };
            let duration_raw: i64 = row.try_get("duration_ms").unwrap_or(0);
            let output_raw: i64 = row.try_get("output_tokens").unwrap_or(0);
            let total_raw: i64 = row.try_get("total_tokens").unwrap_or(0);

            let duration_ms = (duration_raw > 0).then_some(duration_raw as u64);
            let output_tokens = (output_raw > 0).then_some(output_raw as u64);
            let total_tokens = (total_raw > 0).then_some(total_raw as u64);
            let tok_per_sec_x100 = match (output_tokens, duration_ms) {
                (Some(out_tok), Some(ms)) if ms > 0 => {
                    let rate = out_tok.saturating_mul(100_000) / ms;
                    u32::try_from(rate).ok().filter(|v| *v > 0)
                }
                _ => None,
            };

            if duration_ms.is_some() || output_tokens.is_some() || total_tokens.is_some() {
                out.insert(
                    req_id,
                    LinkTurnMetrics {
                        duration_ms,
                        output_tokens,
                        total_tokens,
                        tok_per_sec_x100,
                    },
                );
            }
        }
    }
    out
}

/// Fetches the most recent completed run's metrics for `conversation_id` (used when a live
/// turn settles and Cursor does not send `request_id` on `TurnSettled`).
pub async fn fetch_latest_conversation_metrics(
    store: &Store,
    conversation_id: &str,
) -> Option<LinkTurnMetrics> {
    let row = sqlx::query(
        "SELECT r.run_id, \
                COALESCE(NULLIF(SUM(COALESCE(c.duration_ms, 0)), 0), MAX(r.updated_at_ms - r.created_at_ms)) AS duration_ms, \
                SUM(COALESCE(c.output_tokens, 0)) AS output_tokens, \
                SUM(COALESCE(c.total_tokens, 0)) AS total_tokens \
         FROM runs r \
         LEFT JOIN llm_calls c ON c.run_id = r.run_id \
         WHERE r.conversation_id = ? \
         GROUP BY r.run_id \
         ORDER BY r.updated_at_ms DESC \
         LIMIT 1",
    )
    .bind(conversation_id)
    .fetch_optional(&store.pool)
    .await
    .ok()
    .flatten()?;

    let duration_raw: i64 = row.try_get("duration_ms").unwrap_or(0);
    let output_raw: i64 = row.try_get("output_tokens").unwrap_or(0);
    let total_raw: i64 = row.try_get("total_tokens").unwrap_or(0);

    let duration_ms = (duration_raw > 0).then_some(duration_raw as u64);
    let output_tokens = (output_raw > 0).then_some(output_raw as u64);
    let total_tokens = (total_raw > 0).then_some(total_raw as u64);
    let tok_per_sec_x100 = match (output_tokens, duration_ms) {
        (Some(out_tok), Some(ms)) if ms > 0 => {
            let rate = out_tok.saturating_mul(100_000) / ms;
            u32::try_from(rate).ok().filter(|v| *v > 0)
        }
        _ => None,
    };
    if duration_ms.is_none() && output_tokens.is_none() && total_tokens.is_none() {
        return None;
    }
    Some(LinkTurnMetrics {
        duration_ms,
        output_tokens,
        total_tokens,
        tok_per_sec_x100,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn aggregates_turn_metrics_by_cursor_request_id() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let digest = [7u8; 32];
        sqlx::query(
            "INSERT INTO conversations (conversation_id, updated_at_ms) VALUES ('conv-1', 1000)",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO conversation_checkpoints (checkpoint_id, conversation_id, state_digest, created_at_ms) \
             VALUES (1, 'conv-1', ?, 1000)",
        )
        .bind(&digest[..])
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO runs (run_id, conversation_id, base_checkpoint_id, head_checkpoint_id, \
             run_kind, status, cursor_request_id, created_at_ms, updated_at_ms) \
             VALUES ('run-1', 'conv-1', 1, 1, 'agent', 'completed', 'req-123', 1000, 9000)",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO llm_calls (call_id, run_id, conversation_id, provider_call_index, \
             provider_type, provider_url, request_type, request_url, model_id, display_name, \
             status, created_at_ms, duration_ms, input_tokens, output_tokens, total_tokens, \
             message_count, tool_count, detailed) \
             VALUES ('call-1', 'run-1', 'conv-1', 0, 'openai', 'https://api.example', 'responses', \
             'https://api.example/v1', 'deepseek', 'DeepSeek', 'completed', 1000, 8000, 19310, 1000, 20310, 2, 0, 0)",
        )
        .execute(&store.pool)
        .await
        .unwrap();

        let map = fetch_turn_metrics_by_request_id(&store, &["req-123".into()]).await;
        let m = map.get("req-123").expect("metrics found");
        assert_eq!(m.duration_ms, Some(8_000));
        assert_eq!(m.output_tokens, Some(1_000));
        assert_eq!(m.total_tokens, Some(20_310));
        assert_eq!(m.tok_per_sec_x100, Some(12_500)); // 125.00 tok/s

        let latest = fetch_latest_conversation_metrics(&store, "conv-1")
            .await
            .expect("latest metrics found");
        assert_eq!(latest, *m);
    }
}
