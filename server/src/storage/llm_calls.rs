//! Persists provider call payloads, timing, and usage.
use sqlx::Row;

use crate::{
    model::{LlmCallRequest, LlmCallResponseChunk, LlmCallSummary, NewLlmCall, Usage},
    Result,
};

use super::{now_ms, overview::aggregate, Store};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ContextUsageAnchor {
    pub(crate) context_input_tokens: u64,
    pub(crate) message_count: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct BufferedLlmChunk {
    pub(crate) seq: i64,
    pub(crate) elapsed_ms: i64,
    pub(crate) data: Option<Vec<u8>>,
    pub(crate) byte_count: usize,
}

impl BufferedLlmChunk {
    pub(crate) fn new(seq: i64, elapsed_ms: i64, data: &[u8]) -> Self {
        Self {
            seq,
            elapsed_ms,
            data: Some(data.to_vec()),
            byte_count: data.len(),
        }
    }

    pub(crate) fn metrics(seq: i64, elapsed_ms: i64, byte_count: usize) -> Self {
        Self {
            seq,
            elapsed_ms,
            data: None,
            byte_count,
        }
    }
}

pub(super) const LLM_CALL_SELECT_COLUMNS: &str = "\
    call_id, run_id, conversation_id, provider_call_index, model_hash, provider_type, \
    provider_url, request_type, request_url, model_id, display_name, status, finish_reason, \
    created_at_ms, request_started_at_ms, response_headers_at_ms, first_event_at_ms, \
    first_text_at_ms, finished_at_ms, queue_ms, ttfb_ms, ttft_ms, duration_ms, input_tokens, \
    output_tokens, total_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, \
    usage_json, message_count, tool_count, request_bytes, response_bytes, stream_event_count, \
    http_status, error_kind, error_message, detailed, reasoning_effort, fast, \
    first_valid_response_at_ms, ttfr_ms, redaction_json, failover_json, \
    (SELECT t.trace_json FROM route_requests t WHERE t.id=llm_calls.route_request_id) AS routing_json, \
    (SELECT r.cursor_http_version FROM runs r WHERE r.run_id=llm_calls.run_id \
      AND r.conversation_id=llm_calls.conversation_id) AS cursor_http_version";

/// One keyset page request over provider calls and official Cursor traces.
///
/// The cursor is the raw `(created_at_ms, call_id)` pair; the control layer
/// encodes it into the opaque wire form. Asking for `limit + 1` rows lets the
/// caller detect another page without a count query.
#[derive(Clone, Debug, Default)]
pub struct CallPageQuery {
    pub limit: usize,
    pub cursor: Option<(i64, String)>,
    pub model_hash: Option<String>,
    pub status: Option<String>,
    /// Inclusive lower bound on the call timestamp.
    pub from_ms: Option<i64>,
    /// Exclusive upper bound on the call timestamp.
    pub to_ms: Option<i64>,
}

impl Store {
    pub(crate) async fn capture_details(&self) -> Result<bool> {
        if self
            .quota_signals
            .pause_details
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Ok(false);
        }
        self.detailed_logging().await
    }

    pub async fn detailed_logging(&self) -> Result<bool> {
        let value: String = sqlx::query_scalar(
            "SELECT value_json FROM service_settings WHERE setting_key = 'llm_detailed_logging'",
        )
        .fetch_one(&self.configuration_pool)
        .await?;
        Ok(serde_json::from_str(&value)?)
    }

    pub async fn set_detailed_logging(&self, enabled: bool) -> Result<()> {
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES ('llm_detailed_logging', ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(serde_json::to_string(&enabled)?)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(())
    }

    pub async fn start_llm_call(&self, call: &NewLlmCall) -> Result<()> {
        self.start_routed_call(call, None).await
    }
    pub(crate) async fn start_routed_call(
        &self,
        call: &NewLlmCall,
        route: Option<&str>,
    ) -> Result<()> {
        let _write = self.writes.lock_low().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;

        let now = now_ms();
        sqlx::query(
            r#"INSERT INTO llm_calls(
                call_id, run_id, conversation_id, provider_call_index, model_hash,
                provider_type, provider_url, request_type, request_url, model_id, display_name,
                reasoning_effort, fast, route_request_id, status,
                created_at_ms, request_started_at_ms, queue_ms, message_count, tool_count, detailed
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'running', ?, ?, 0, ?, ?, ?)"#,
        )
        .bind(&call.call_id)
        .bind(&call.run_id)
        .bind(&call.conversation_id)
        .bind(call.provider_call_index)
        .bind(&call.model_hash)
        .bind(call.provider_type.as_str())
        .bind(&call.provider_url)
        .bind(call.request_type.as_str())
        .bind(&call.request_url)
        .bind(&call.model_id)
        .bind(&call.display_name)
        .bind(&call.reasoning_effort)
        .bind(call.fast)
        .bind(route)
        .bind(now)
        .bind(now)
        .bind(call.message_count as i64)
        .bind(call.tool_count as i64)
        .bind(call.detailed)
        .execute(&mut *tx)
        .await?;
        aggregate::started(&mut tx, &call.call_id).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records the request snapshot the provider already serialized.
    ///
    /// `body_json` is the exact byte payload handed to `reqwest`, so the
    /// recorded request cannot drift from what the provider actually sent and
    /// the server never serializes the same body twice.
    pub async fn record_llm_request(
        &self,
        call_id: &str,
        headers: &serde_json::Value,
        body_json: &str,
        detailed: bool,
    ) -> Result<()> {
        let headers_json = detailed
            .then(|| serde_json::to_string(headers))
            .transpose()?;
        let _write = self.writes.lock_low().await;
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if detailed {
            sqlx::query("INSERT INTO llm_call_requests(call_id, headers_json, body_json, byte_count) SELECT ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM llm_calls WHERE call_id = ?)")
                .bind(call_id)
                .bind(headers_json)
                .bind(body_json)
                .bind(body_json.len() as i64)
                .bind(call_id)
                .execute(&mut *transaction)
                .await?;
        }
        sqlx::query("UPDATE llm_calls SET request_bytes = ? WHERE call_id = ?")
            .bind(body_json.len() as i64)
            .bind(call_id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn record_llm_redaction(
        &self,
        call_id: &str,
        audit: &crate::redaction::RedactionAudit,
    ) -> Result<()> {
        let json = serde_json::to_string(audit)?;
        let _write = self.writes.lock_low().await;
        sqlx::query("UPDATE llm_calls SET redaction_json = ? WHERE call_id = ?")
            .bind(json)
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn record_llm_response_headers(
        &self,
        call_id: &str,
        elapsed_ms: i64,
        http_status: u16,
    ) -> Result<()> {
        let _write = self.writes.lock_low().await;
        sqlx::query("UPDATE llm_calls SET response_headers_at_ms = ?, ttfb_ms = ?, http_status = ? WHERE call_id = ?")
            .bind(now_ms())
            .bind(elapsed_ms)
            .bind(http_status as i64)
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn record_llm_chunk(
        &self,
        call_id: &str,
        seq: i64,
        elapsed_ms: i64,
        data: &[u8],
        detailed: bool,
    ) -> Result<()> {
        let chunk = if detailed {
            BufferedLlmChunk::new(seq, elapsed_ms, data)
        } else {
            BufferedLlmChunk::metrics(seq, elapsed_ms, data.len())
        };
        self.record_llm_chunks(call_id, &[chunk], detailed).await
    }

    pub(crate) async fn record_llm_chunks(
        &self,
        call_id: &str,
        chunks: &[BufferedLlmChunk],
        detailed: bool,
    ) -> Result<()> {
        if chunks.is_empty() {
            return Ok(());
        }
        let byte_count = chunks
            .iter()
            .map(|chunk| chunk.byte_count as i64)
            .sum::<i64>();
        let event_count = chunks.len() as i64;
        let _write = self.writes.lock_low().await;
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if detailed {
            for chunk in chunks {
                let data = chunk.data.as_deref().ok_or_else(|| {
                    crate::Error::Store("detailed LLM chunk is missing payload data".into())
                })?;
                sqlx::query("INSERT INTO llm_call_response_chunks(call_id, seq, received_offset_ms, data, byte_count) SELECT ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM llm_calls WHERE call_id = ?)")
                    .bind(call_id)
                    .bind(chunk.seq)
                    .bind(chunk.elapsed_ms)
                    .bind(data)
                    .bind(chunk.byte_count as i64)
                    .bind(call_id)
                    .execute(&mut *transaction)
                    .await?;
            }
        }
        sqlx::query("UPDATE llm_calls SET first_event_at_ms = COALESCE(first_event_at_ms, ?), response_bytes = response_bytes + ?, stream_event_count = stream_event_count + ? WHERE call_id = ?")
            .bind(now_ms())
            .bind(byte_count)
            .bind(event_count)
            .bind(call_id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Adds payload bytes and events that were dropped before reaching
    /// `record_llm_chunks`. The counts stay exact even when detail is discarded.
    pub(crate) async fn record_llm_chunk_totals(
        &self,
        call_id: &str,
        bytes: i64,
        events: i64,
    ) -> Result<()> {
        if bytes == 0 && events == 0 {
            return Ok(());
        }
        let _write = self.writes.lock_low().await;
        sqlx::query(
            "UPDATE llm_calls SET response_bytes = response_bytes + ?, stream_event_count = stream_event_count + ? WHERE call_id = ?",
        )
        .bind(bytes)
        .bind(events)
        .bind(call_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn record_llm_first_valid_response(
        &self,
        call_id: &str,
        elapsed_ms: i64,
    ) -> Result<()> {
        let _write = self.writes.lock_low().await;
        sqlx::query("UPDATE llm_calls SET first_valid_response_at_ms = COALESCE(first_valid_response_at_ms, ?), ttfr_ms = COALESCE(ttfr_ms, ?) WHERE call_id = ?")
            .bind(now_ms())
            .bind(elapsed_ms)
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn record_llm_first_text(&self, call_id: &str, elapsed_ms: i64) -> Result<()> {
        let _write = self.writes.lock_low().await;
        sqlx::query("UPDATE llm_calls SET first_text_at_ms = COALESCE(first_text_at_ms, ?), ttft_ms = COALESCE(ttft_ms, ?) WHERE call_id = ?")
            .bind(now_ms())
            .bind(elapsed_ms)
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn record_llm_usage(&self, call_id: &str, usage: Usage) -> Result<()> {
        let usage_json = serde_json::to_string(&usage)?;
        let _write = self.writes.lock_low().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        aggregate::usage(&mut tx, call_id, -1).await?;
        sqlx::query("UPDATE llm_calls SET input_tokens = ?, output_tokens = ?, total_tokens = ?, cache_read_tokens = ?, cache_write_tokens = ?, reasoning_tokens = ?, usage_json = ? WHERE call_id = ?")
            .bind(as_i64(usage.input_tokens))
            .bind(as_i64(usage.output_tokens))
            .bind(as_i64(usage.total_tokens))
            .bind(as_i64(usage.cache_read_tokens))
            .bind(as_i64(usage.cache_write_tokens))
            .bind(as_i64(usage.reasoning_tokens))
            .bind(usage_json)
            .bind(call_id)
            .execute(&mut *tx)
            .await?;
        aggregate::usage(&mut tx, call_id, 1).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn finish_llm_call(
        &self,
        call_id: &str,
        status: &str,
        finish_reason: Option<&str>,
        elapsed_ms: i64,
        error_kind: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<()> {
        let _write = self.writes.lock_low().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        aggregate::finish(&mut tx, aggregate::Running::Call(call_id), status).await?;
        sqlx::query("UPDATE llm_calls SET status = ?, finish_reason = ?, finished_at_ms = ?, duration_ms = ?, error_kind = ?, error_message = ? WHERE call_id = ? AND status = 'running'")
            .bind(status)
            .bind(finish_reason)
            .bind(now_ms())
            .bind(elapsed_ms)
            .bind(error_kind)
            .bind(error_message)
            .bind(call_id)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn latest_context_usage(
        &self,
        conversation_id: &str,
    ) -> Result<Option<ContextUsageAnchor>> {
        let row = sqlx::query(
            "SELECT usage_json, message_count FROM llm_calls
             WHERE conversation_id = ?
               AND json_extract(usage_json, '$.context_input_tokens') IS NOT NULL
             ORDER BY created_at_ms DESC, rowid DESC
             LIMIT 1",
        )
        .bind(conversation_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let usage: Usage = serde_json::from_str(row.try_get("usage_json")?)?;
        let Some(context_input_tokens) = usage.context_input_tokens else {
            return Ok(None);
        };
        let message_count = row.try_get::<i64, _>("message_count")?;
        let Ok(message_count) = usize::try_from(message_count) else {
            return Ok(None);
        };
        Ok(Some(ContextUsageAnchor {
            context_input_tokens,
            message_count,
        }))
    }

    pub async fn llm_calls(&self, limit: i64) -> Result<Vec<LlmCallSummary>> {
        let sql = format!(
            "SELECT {LLM_CALL_SELECT_COLUMNS} FROM llm_calls ORDER BY created_at_ms DESC LIMIT ?"
        );
        let rows = sqlx::query(&sql)
            .bind(limit.clamp(1, 500))
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(summary_from_row).collect()
    }

    /// One keyset page ordered by `(created_at_ms DESC, call_id DESC)`.
    ///
    /// Every filter is applied on the database side so the control layer never
    /// loads calls it will discard.
    /// Restrict the scan to today's index range. A harness request ID is not
    /// a user turn. Count only Cursor's root runs, never retries or subagents.
    pub(crate) async fn client_activity(
        &self,
        start: i64,
        end: i64,
    ) -> Result<(Option<i64>, Vec<LlmCallSummary>)> {
        let rows=sqlx::query(
            "WITH activity AS (
                SELECT c.call_id, c.created_at_ms, c.run_id, c.conversation_id,
                  CASE
                   WHEN c.run_id GLOB 'harness:codex:*' THEN 'codex'
                   WHEN c.run_id GLOB 'harness:claude-code:*' THEN 'claude_code'
                   WHEN c.run_id GLOB 'harness:claude-desktop:*' THEN 'claude_desktop'
                   ELSE 'cursor' END AS client
                FROM llm_calls c
                LEFT JOIN route_requests t ON t.id=c.route_request_id
                WHERE c.created_at_ms>=? AND c.created_at_ms<?
                 AND c.call_id NOT GLOB 'acp:panel:*'
                 AND c.run_id NOT GLOB 'external-api:*'
                 AND c.run_id NOT GLOB 'harness:grok-cli:*'
                 AND c.run_id NOT GLOB 'model-test-*' AND c.call_id NOT GLOB 'model-test-*'
                 AND COALESCE(json_extract(t.trace_json,'$.test'),0)=0
             )
             SELECT a.client, MAX(printf('%020d', a.created_at_ms)||a.call_id) AS latest,
                COUNT(DISTINCT CASE
                    WHEN a.call_id GLOB 'acp:cursor:*' THEN a.run_id
                    WHEN a.call_id NOT GLOB 'acp:delegate:*' AND r.parent_run_id IS NULL THEN r.run_id END) AS messages,
                SUM(r.run_id IS NULL AND a.call_id NOT GLOB 'acp:*') AS missing
             FROM activity a LEFT JOIN runs r ON a.client='cursor' AND r.run_id=a.run_id
              AND r.conversation_id=a.conversation_id GROUP BY a.client"
        ).bind(start).bind(end).fetch_all(&self.pool).await?;
        let mut count = Some(0);
        let mut latest = Vec::with_capacity(rows.len());
        for row in rows {
            if row.try_get::<&str, _>("client")? == "cursor" {
                count = if row.try_get::<i64, _>("missing")? == 0 {
                    Some(row.try_get("messages")?)
                } else {
                    None
                };
            }
            let key = row.try_get::<&str, _>("latest")?;
            if let Some(call) = self.llm_call(&key[20..]).await? {
                latest.push(call)
            }
        }
        Ok((count, latest))
    }

    pub async fn llm_calls_page(&self, page: &CallPageQuery) -> Result<Vec<LlmCallSummary>> {
        use sqlx::{QueryBuilder, Sqlite};

        let mut builder = QueryBuilder::<Sqlite>::new("SELECT ");
        builder.push(LLM_CALL_SELECT_COLUMNS);
        builder.push(" FROM llm_calls WHERE 1 = 1");
        if let Some(model_hash) = &page.model_hash {
            builder
                .push(" AND model_hash = ")
                .push_bind(model_hash.clone());
        }
        if let Some(status) = &page.status {
            builder.push(" AND status = ").push_bind(status.clone());
        }
        if let Some(from_ms) = page.from_ms {
            builder.push(" AND created_at_ms >= ").push_bind(from_ms);
        }
        if let Some(to_ms) = page.to_ms {
            builder.push(" AND created_at_ms < ").push_bind(to_ms);
        }
        if let Some((created_at_ms, call_id)) = &page.cursor {
            builder
                .push(" AND (created_at_ms < ")
                .push_bind(*created_at_ms)
                .push(" OR (created_at_ms = ")
                .push_bind(*created_at_ms)
                .push(" AND call_id < ")
                .push_bind(call_id.clone())
                .push("))");
        }
        builder
            .push(" ORDER BY created_at_ms DESC, call_id DESC LIMIT ")
            .push_bind(i64::try_from(page.limit).unwrap_or(i64::MAX).max(1));
        let rows = builder.build().fetch_all(&self.pool).await?;
        rows.into_iter().map(summary_from_row).collect()
    }

    pub async fn llm_call(&self, call_id: &str) -> Result<Option<LlmCallSummary>> {
        let sql = format!("SELECT {LLM_CALL_SELECT_COLUMNS} FROM llm_calls WHERE call_id = ?");
        sqlx::query(&sql)
            .bind(call_id)
            .fetch_optional(&self.pool)
            .await?
            .map(summary_from_row)
            .transpose()
    }

    // Byte counters survive detail cleanup. Check the indexed rows without loading payloads.
    pub(crate) async fn llm_call_payloads_present(&self, call_id: &str) -> Result<(bool, bool)> {
        Ok(sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM llm_call_requests WHERE call_id = ?),
                    EXISTS(SELECT 1 FROM llm_call_response_chunks WHERE call_id = ?)",
        )
        .bind(call_id)
        .bind(call_id)
        .fetch_one(&self.pool)
        .await?)
    }

    pub async fn llm_call_request(&self, call_id: &str) -> Result<Option<LlmCallRequest>> {
        let row = sqlx::query(
            "SELECT headers_json, body_json, byte_count FROM llm_call_requests WHERE call_id = ?",
        )
        .bind(call_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok(LlmCallRequest {
                headers: serde_json::from_str(row.try_get("headers_json")?)?,
                body: serde_json::from_str(row.try_get("body_json")?)?,
                byte_count: row.try_get("byte_count")?,
            })
        })
        .transpose()
    }

    pub async fn llm_call_chunks(&self, call_id: &str) -> Result<Vec<LlmCallResponseChunk>> {
        let rows = sqlx::query("SELECT seq, received_offset_ms, data, byte_count FROM llm_call_response_chunks WHERE call_id = ? ORDER BY seq")
            .bind(call_id)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(LlmCallResponseChunk {
                    seq: row.try_get("seq")?,
                    received_offset_ms: row.try_get("received_offset_ms")?,
                    data: String::from_utf8_lossy(&row.try_get::<Vec<u8>, _>("data")?).into_owned(),
                    byte_count: row.try_get("byte_count")?,
                })
            })
            .collect()
    }

    /// Reads a bounded slice of response chunks plus the total chunk count so
    /// the UI never loads or joins an unbounded stream in one request.
    pub async fn llm_call_chunks_page(
        &self,
        call_id: &str,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<LlmCallResponseChunk>, i64)> {
        let total: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM llm_call_response_chunks WHERE call_id = ?")
                .bind(call_id)
                .fetch_one(&self.pool)
                .await?;
        let rows = sqlx::query(
            "SELECT seq, received_offset_ms, data, byte_count
             FROM llm_call_response_chunks
             WHERE call_id = ?
             ORDER BY seq
             LIMIT ? OFFSET ?",
        )
        .bind(call_id)
        .bind(limit.clamp(1, 500))
        .bind(offset.max(0))
        .fetch_all(&self.pool)
        .await?;
        let chunks = rows
            .into_iter()
            .map(|row| {
                Ok(LlmCallResponseChunk {
                    seq: row.try_get("seq")?,
                    received_offset_ms: row.try_get("received_offset_ms")?,
                    data: String::from_utf8_lossy(&row.try_get::<Vec<u8>, _>("data")?).into_owned(),
                    byte_count: row.try_get("byte_count")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((chunks, total))
    }
}

fn as_i64(value: Option<u64>) -> Option<i64> {
    value.map(|value| value.min(i64::MAX as u64) as i64)
}

pub(super) fn summary_from_row(row: sqlx::sqlite::SqliteRow) -> Result<LlmCallSummary> {
    let usage = row.try_get::<Option<String>, _>("usage_json")?;
    let redaction = row.try_get::<Option<String>, _>("redaction_json")?;
    Ok(LlmCallSummary {
        routing: row
            .try_get::<Option<String>, _>("routing_json")?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?,
        failover: row
            .try_get::<Option<String>, _>("failover_json")?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?,
        cursor_http_version: row.try_get("cursor_http_version")?,
        call_id: row.try_get("call_id")?,
        run_id: row.try_get("run_id")?,
        conversation_id: row.try_get("conversation_id")?,
        provider_call_index: row.try_get("provider_call_index")?,
        model_hash: row.try_get("model_hash")?,
        provider_type: row.try_get("provider_type")?,
        provider_url: row.try_get("provider_url")?,
        request_type: row.try_get("request_type")?,
        request_url: row.try_get("request_url")?,
        model_id: row.try_get("model_id")?,
        display_name: row.try_get("display_name")?,
        reasoning_effort: row.try_get("reasoning_effort")?,
        fast: Some(row.try_get("fast")?),
        status: row.try_get("status")?,
        finish_reason: row.try_get("finish_reason")?,
        created_at_ms: row.try_get("created_at_ms")?,
        request_started_at_ms: row.try_get("request_started_at_ms")?,
        response_headers_at_ms: row.try_get("response_headers_at_ms")?,
        first_event_at_ms: row.try_get("first_event_at_ms")?,
        first_text_at_ms: row.try_get("first_text_at_ms")?,
        first_valid_response_at_ms: row.try_get("first_valid_response_at_ms")?,
        finished_at_ms: row.try_get("finished_at_ms")?,
        queue_ms: row.try_get("queue_ms")?,
        ttfb_ms: row.try_get("ttfb_ms")?,
        ttft_ms: row.try_get("ttft_ms")?,
        ttfr_ms: row.try_get("ttfr_ms")?,
        duration_ms: row.try_get("duration_ms")?,
        input_tokens: row.try_get("input_tokens")?,
        output_tokens: row.try_get("output_tokens")?,
        total_tokens: row.try_get("total_tokens")?,
        cache_read_tokens: row.try_get("cache_read_tokens")?,
        cache_write_tokens: row.try_get("cache_write_tokens")?,
        reasoning_tokens: row.try_get("reasoning_tokens")?,
        usage: usage
            .map(|value| serde_json::from_str(&value))
            .transpose()?,
        message_count: row.try_get("message_count")?,
        tool_count: row.try_get("tool_count")?,
        request_bytes: row.try_get("request_bytes")?,
        response_bytes: row.try_get("response_bytes")?,
        stream_event_count: row.try_get("stream_event_count")?,
        http_status: row.try_get("http_status")?,
        error_kind: row.try_get("error_kind")?,
        error_message: row.try_get("error_message")?,
        detailed: row.try_get("detailed")?,
        redaction: redaction
            .map(|value| serde_json::from_str(&value))
            .transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProviderType;

    /// 插件模型不在 model_configs 中,调用记录必须照常落库并可按其稳定 ID 筛选。
    #[tokio::test]
    async fn plugin_calls_record_without_a_model_config_row() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();
        let plugin_model = "plugin:dev.example/codex/gpt-test";
        store
            .start_llm_call(&NewLlmCall {
                call_id: "plugin-call".into(),
                run_id: "run".into(),
                conversation_id: "conversation".into(),
                provider_call_index: 0,
                model_hash: plugin_model.into(),
                provider_type: ProviderType::Plugin,
                provider_url: "plugin://dev.example/codex".into(),
                request_type: ProviderType::Plugin,
                request_url: "plugin://dev.example/codex".into(),
                model_id: "gpt-test".into(),
                display_name: "GPT Test".into(),
                reasoning_effort: None,
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            })
            .await
            .unwrap();
        store
            .finish_llm_call("plugin-call", "completed", None, 10, None, None)
            .await
            .unwrap();
        let overview = store
            .overview(None, None, Some(&format!("[\"{plugin_model}\"]")), None)
            .await
            .unwrap();
        assert_eq!(overview.metrics.llm_calls, 1);
        assert_eq!(overview.metrics.successful_calls, 1);
        assert_eq!(overview.observed_models.len(), 1);
        assert_eq!(overview.observed_models[0].model_hash, plugin_model);

        // An ordinary model with the exact same raw model_id must not collide when filtering by model_hash.
        store
            .start_llm_call(&NewLlmCall {
                call_id: "builtin-call".into(),
                run_id: "run-2".into(),
                conversation_id: "conversation".into(),
                provider_call_index: 0,
                model_hash: "builtin-hash-1".into(),
                provider_type: ProviderType::OpenAiChat,
                provider_url: "https://api.example.com".into(),
                request_type: ProviderType::OpenAiChat,
                request_url: "https://api.example.com/v1/chat/completions".into(),
                model_id: "gpt-test".into(),
                display_name: "GPT Test".into(),
                reasoning_effort: None,
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            })
            .await
            .unwrap();
        store
            .finish_llm_call("builtin-call", "completed", None, 10, None, None)
            .await
            .unwrap();
        let (messages, latest) = store.client_activity(0, i64::MAX).await.unwrap();
        assert_eq!(messages, None, "missing runs must not count as messages");
        assert_eq!(latest.len(), 1);
        assert_eq!(store.client_activity(0, 1).await.unwrap().0, Some(0));

        // Even a one-group page must contain both calls from this session.
        let mut page = CallPageQuery {
            limit: 2,
            ..CallPageQuery::default()
        };
        let session = store
            .call_groups(&page, "session", Some("cursor"))
            .await
            .unwrap();
        assert_eq!(session.calls.len(), 2);
        assert!(session.next.is_none());
        let first = store.call_groups(&page, "request", None).await.unwrap();
        assert_eq!(first.calls.len(), 1);
        assert!(first.next.is_some());
        page.cursor = first.next;
        let second = store.call_groups(&page, "request", None).await.unwrap();
        assert_eq!(second.calls.len(), 1);
        assert_ne!(first.calls[0].call_id, second.calls[0].call_id);
        assert!(second.next.is_none());
        let filtered = store
            .call_groups(&page, "session", Some("codex"))
            .await
            .unwrap();
        assert!(filtered.calls.is_empty());

        let plugin_page = store
            .llm_calls_page(&CallPageQuery {
                limit: 10,
                model_hash: Some(plugin_model.into()),
                status: Some("completed".into()),
                ..CallPageQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(plugin_page.len(), 1);
        assert_eq!(plugin_page[0].call_id, "plugin-call");
    }

    #[tokio::test]
    async fn latest_context_usage_follows_conversation_chronology() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();

        for (call_id, model_id, context_input_tokens, message_count) in [
            ("call-a-1", "model-a", 100_u64, 3_usize),
            ("call-b", "model-b", 200_u64, 5_usize),
            ("call-a-2", "model-a", 300_u64, 7_usize),
        ] {
            store
                .start_llm_call(&NewLlmCall {
                    call_id: call_id.into(),
                    run_id: format!("run-{call_id}"),
                    conversation_id: "conversation".into(),
                    provider_call_index: 0,
                    model_hash: model_id.into(),
                    provider_type: ProviderType::Plugin,
                    provider_url: "plugin://test".into(),
                    request_type: ProviderType::Plugin,
                    request_url: "plugin://test".into(),
                    model_id: model_id.into(),
                    display_name: model_id.into(),
                    reasoning_effort: None,
                    fast: false,
                    message_count,
                    tool_count: 0,
                    detailed: false,
                })
                .await
                .unwrap();
            store
                .record_llm_usage(
                    call_id,
                    Usage {
                        input_tokens: Some(context_input_tokens),
                        context_input_tokens: Some(context_input_tokens),
                        output_tokens: Some(10),
                        total_tokens: Some(context_input_tokens + 10),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
        }

        assert_eq!(
            store.latest_context_usage("conversation").await.unwrap(),
            Some(ContextUsageAnchor {
                context_input_tokens: 300,
                message_count: 7,
            })
        );
        assert_eq!(store.latest_context_usage("other").await.unwrap(), None);
    }

    #[tokio::test]
    async fn redaction_settings_and_call_audit_roundtrip_without_raw_secrets() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();

        let saved_settings = store
            .set_redaction_settings(crate::redaction::RedactionSettings {
                enabled: true,
                mask_secrets: true,
                shape_secrets: true,
                custom_words: vec!["Nightjar".into()],
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(store.redaction_settings().await.unwrap(), saved_settings);

        store
            .start_llm_call(&NewLlmCall {
                call_id: "redacted-call".into(),
                run_id: "run-r".into(),
                conversation_id: "conv-r".into(),
                provider_call_index: 0,
                model_hash: "m1".into(),
                provider_type: ProviderType::OpenAiChat,
                provider_url: "https://api.example.com".into(),
                request_type: ProviderType::OpenAiChat,
                request_url: "https://api.example.com/v1/chat/completions".into(),
                model_id: "gpt-test".into(),
                display_name: "GPT Test".into(),
                reasoning_effort: None,
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            })
            .await
            .unwrap();
        let audit = crate::redaction::RedactionAudit {
            total_masked: 2,
            total_warned: 0,
            blocked: false,
            rerouted_to: None,
            restored: 2,
            unresolved: 0,
            model_degraded: false,
            items: vec![crate::redaction::RedactionAuditItem {
                placeholder: "{{API_KEY_1234abcd}}".into(),
                kind: "API_KEY".into(),
                finder: "rule".into(),
                head: "sk-proj-".into(),
                len: 40,
                count: 2,
                restored: 2,
                action: crate::redaction::RedactionAction::Mask,
            }],
        };
        store
            .record_llm_redaction("redacted-call", &audit)
            .await
            .unwrap();
        store
            .finish_llm_call("redacted-call", "completed", Some("stop"), 12, None, None)
            .await
            .unwrap();

        let loaded = store.llm_call("redacted-call").await.unwrap().unwrap();
        assert_eq!(loaded.redaction, Some(audit));

        // Legacy persisted JSON without per-item `restored` field must still deserialize cleanly.
        let legacy_json = r#"{"total_masked":1,"total_warned":0,"blocked":false,"restored":0,"unresolved":0,"items":[{"placeholder":"{{API_KEY_1234abcd}}","kind":"API_KEY","finder":"rule","head":"sk-proj-","len":40,"count":1,"action":"mask"}]}"#;
        let legacy: crate::redaction::RedactionAudit = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy.items[0].restored, 0);
    }

    #[tokio::test]
    async fn observed_models_mark_test_only_when_only_model_tests_exist() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("observed.db").display()
        ))
        .await
        .unwrap();

        let make_call = |call_id: &str, model_hash: &str| NewLlmCall {
            call_id: call_id.into(),
            run_id: call_id.into(),
            conversation_id: call_id.into(),
            provider_call_index: 0,
            model_hash: model_hash.into(),
            provider_type: ProviderType::Plugin,
            provider_url: "plugin://community.opencode/p".into(),
            request_type: ProviderType::Plugin,
            request_url: "plugin://community.opencode/p".into(),
            model_id: "m".into(),
            display_name: "Model".into(),
            reasoning_effort: None,
            fast: false,
            message_count: 1,
            tool_count: 0,
            detailed: false,
        };

        // 1. Model with only connectivity test calls -> test_only = true.
        store
            .start_llm_call(&make_call(
                "model-test-1",
                "plugin:community.opencode/p/test-only",
            ))
            .await
            .unwrap();
        store
            .finish_llm_call("model-test-1", "completed", None, 10, None, None)
            .await
            .unwrap();

        // 2. Model with both a test call and a real call -> test_only = false.
        store
            .start_llm_call(&make_call(
                "model-test-2",
                "plugin:community.opencode/p/mixed",
            ))
            .await
            .unwrap();
        store
            .finish_llm_call("model-test-2", "completed", None, 10, None, None)
            .await
            .unwrap();
        store
            .start_llm_call(&make_call(
                "real-call-1",
                "plugin:community.opencode/p/mixed",
            ))
            .await
            .unwrap();
        store
            .finish_llm_call("real-call-1", "completed", None, 10, None, None)
            .await
            .unwrap();

        let overview = store.overview(None, None, None, None).await.unwrap();
        let test_only_model = overview
            .observed_models
            .iter()
            .find(|item| item.model_hash == "plugin:community.opencode/p/test-only")
            .unwrap();
        let mixed_model = overview
            .observed_models
            .iter()
            .find(|item| item.model_hash == "plugin:community.opencode/p/mixed")
            .unwrap();
        assert!(test_only_model.test_only);
        assert!(!mixed_model.test_only);
    }
}
