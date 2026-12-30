//! Persists Cursor request traces and artifacts.
use sqlx::{Row, Sqlite, Transaction};

use crate::{
    model::{CursorRunTraceArtifact, CursorRunTraceSummary},
    Error, Result,
};

use super::{now_ms, BlobId, ObjectKind, Store};

#[derive(Clone, Debug)]
pub(crate) struct BufferedCursorTraceChunk {
    pub(crate) source: String,
    pub(crate) data: Vec<u8>,
}

impl BufferedCursorTraceChunk {
    pub(crate) fn new(source: &str, data: &[u8]) -> Self {
        Self {
            source: source.into(),
            data: data.to_vec(),
        }
    }
}

impl Store {
    pub async fn start_cursor_trace_if_detailed(
        &self,
        request_id: &str,
        conversation_id: Option<&str>,
        route: &str,
        model_id: Option<&str>,
        http_version: Option<&str>,
    ) -> Result<bool> {
        if self.cursor_trace_exists(request_id).await? {
            return Ok(true);
        }
        if !self.capture_details().await? {
            return Ok(false);
        }
        let _write = self.writes.lock_low().await;
        sqlx::query(
            "INSERT OR IGNORE INTO cursor_run_traces(
                request_id, conversation_id, route, model_id, status, received_at_ms,cursor_http_version
             ) VALUES (?, ?, ?, ?, 'running', ?,?)",
        )
        .bind(request_id)
        .bind(conversation_id)
        .bind(route)
        .bind(model_id)
        .bind(now_ms())
        .bind(http_version)
        .execute(&self.pool)
        .await?;
        Ok(true)
    }

    pub async fn cursor_trace_exists(&self, request_id: &str) -> Result<bool> {
        Ok(sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM cursor_run_traces WHERE request_id = ?)",
        )
        .bind(request_id)
        .fetch_one(&self.pool)
        .await?)
    }

    pub async fn append_cursor_trace_request(
        &self,
        request_id: &str,
        artifact_type: &str,
        source: &str,
        data: &[u8],
        metadata: &serde_json::Value,
    ) -> Result<()> {
        let metadata_json = serde_json::to_string(metadata)?;
        // The payload lands on disk before the row that references it. A crash
        // between the two leaves an unreferenced object for the sweep, never a
        // row pointing at a partial payload.
        let blob_id = self.put_object(ObjectKind::Trace, data).await?;
        let _write = self.writes.lock_low().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        Self::link_cursor_trace_artifact_tx(
            &mut tx,
            request_id,
            artifact_type,
            source,
            &blob_id,
            &metadata_json,
        )
        .await?;
        sqlx::query(
            "UPDATE cursor_run_traces
             SET request_bytes = request_bytes + ? WHERE request_id = ?",
        )
        .bind(as_i64(data.len()))
        .bind(request_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn append_cursor_trace_artifact(
        &self,
        request_id: &str,
        artifact_type: &str,
        source: &str,
        data: &[u8],
        metadata: &serde_json::Value,
    ) -> Result<()> {
        let metadata_json = serde_json::to_string(metadata)?;
        let blob_id = self.put_object(ObjectKind::Trace, data).await?;
        let _write = self.writes.lock_low().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        Self::link_cursor_trace_artifact_tx(
            &mut tx,
            request_id,
            artifact_type,
            source,
            &blob_id,
            &metadata_json,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn link_cursor_trace_artifact(
        &self,
        request_id: &str,
        artifact_type: &str,
        source: &str,
        blob_id: &BlobId,
        metadata: &serde_json::Value,
    ) -> Result<()> {
        let metadata_json = serde_json::to_string(metadata)?;
        let _write = self.writes.lock_low().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        Self::link_cursor_trace_artifact_tx(
            &mut tx,
            request_id,
            artifact_type,
            source,
            blob_id,
            &metadata_json,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn link_cursor_trace_artifact_tx(
        tx: &mut Transaction<'_, Sqlite>,
        request_id: &str,
        artifact_type: &str,
        source: &str,
        blob_id: &BlobId,
        metadata_json: &str,
    ) -> Result<()> {
        let next: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(seq), -1) + 1
             FROM cursor_run_trace_artifacts WHERE request_id = ?",
        )
        .bind(request_id)
        .fetch_one(&mut **tx)
        .await?;
        sqlx::query(
            "INSERT INTO cursor_run_trace_artifacts(
                request_id, seq, artifact_type, source, digest, metadata_json, created_at_ms
             ) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(request_id)
        .bind(next)
        .bind(artifact_type)
        .bind(source)
        .bind(blob_id.as_bytes().as_slice())
        .bind(metadata_json)
        .bind(now_ms())
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    pub async fn start_cursor_trace_response(&self, request_id: &str, status: u16) -> Result<()> {
        let now = now_ms();
        let _write = self.writes.lock_low().await;
        sqlx::query(
            "UPDATE cursor_run_traces
             SET status = 'running', http_status = ?,
                 first_response_at_ms = COALESCE(first_response_at_ms, ?),
                 finished_at_ms = NULL, error_message = NULL
             WHERE request_id = ?",
        )
        .bind(status as i64)
        .bind(now)
        .bind(request_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn add_cursor_trace_response_chunk(
        &self,
        request_id: &str,
        source: &str,
        data: &[u8],
    ) -> Result<()> {
        self.add_cursor_trace_response_chunks(
            request_id,
            &[BufferedCursorTraceChunk::new(source, data)],
        )
        .await
    }

    pub(crate) async fn add_cursor_trace_response_chunks(
        &self,
        request_id: &str,
        chunks: &[BufferedCursorTraceChunk],
    ) -> Result<()> {
        if chunks.is_empty() {
            return Ok(());
        }
        let response_bytes = chunks.iter().map(|chunk| chunk.data.len()).sum::<usize>();
        let mut objects = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            objects.push(self.put_object(ObjectKind::Trace, &chunk.data).await?);
        }
        let _write = self.writes.lock_low().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for (chunk, blob_id) in chunks.iter().zip(objects) {
            let metadata_json =
                serde_json::to_string(&serde_json::json!({"byte_count": chunk.data.len()}))?;
            Self::link_cursor_trace_artifact_tx(
                &mut tx,
                request_id,
                "run_sse_chunk",
                &chunk.source,
                &blob_id,
                &metadata_json,
            )
            .await?;
        }
        sqlx::query(
            "UPDATE cursor_run_traces
             SET response_bytes = response_bytes + ?,
                 response_event_count = response_event_count + ?,
                 first_response_at_ms = COALESCE(first_response_at_ms, ?)
             WHERE request_id = ?",
        )
        .bind(as_i64(response_bytes))
        .bind(chunks.len() as i64)
        .bind(now_ms())
        .bind(request_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn finish_cursor_trace(&self, request_id: &str, error: Option<&str>) -> Result<()> {
        let _write = self.writes.lock_low().await;
        sqlx::query(
            "UPDATE cursor_run_traces
             SET status = ?, finished_at_ms = ?, error_message = ?
             WHERE request_id = ?",
        )
        .bind(if error.is_some() {
            "error"
        } else {
            "completed"
        })
        .bind(now_ms())
        .bind(error)
        .bind(request_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn cursor_trace_for_run(
        &self,
        run_id: &str,
        conversation_id: &str,
    ) -> Result<Option<CursorRunTraceSummary>> {
        sqlx::query("SELECT t.request_id,t.conversation_id,t.route,t.model_id,t.status,t.request_bytes,
             t.response_bytes,t.response_event_count,t.http_status,t.received_at_ms,t.first_response_at_ms,
             t.finished_at_ms,t.error_message,t.cursor_http_version
             FROM runs r JOIN cursor_run_traces t ON t.request_id=r.cursor_request_id
             WHERE r.run_id=? AND r.conversation_id=? AND t.route='local_byok'
               AND (t.conversation_id IS NULL OR t.conversation_id=r.conversation_id)")
            .bind(run_id).bind(conversation_id).fetch_optional(&self.pool).await?.map(trace_from_row).transpose()
    }

    pub async fn cursor_trace(&self, request_id: &str) -> Result<Option<CursorRunTraceSummary>> {
        sqlx::query("SELECT * FROM cursor_run_traces WHERE request_id = ?")
            .bind(request_id)
            .fetch_optional(&self.pool)
            .await?
            .map(trace_from_row)
            .transpose()
    }

    pub async fn official_cursor_traces(&self, limit: i64) -> Result<Vec<CursorRunTraceSummary>> {
        let rows = sqlx::query(
            "SELECT * FROM cursor_run_traces
             WHERE route = 'cursor_official'
             ORDER BY received_at_ms DESC LIMIT ?",
        )
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(trace_from_row).collect()
    }

    /// One keyset page of official Cursor traces in the call-list order.
    ///
    /// The synthetic call id is `cursor:<request_id>`; a constant prefix does
    /// not change string ordering, so `request_id` is compared directly.
    pub async fn official_cursor_traces_page(
        &self,
        page: &super::CallPageQuery,
    ) -> Result<Vec<CursorRunTraceSummary>> {
        use sqlx::{QueryBuilder, Sqlite};

        // Official Cursor traces never belong to a configured BYOK or plugin model_hash.
        if page.model_hash.is_some() {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::<Sqlite>::new(
            "SELECT * FROM cursor_run_traces WHERE route = 'cursor_official'",
        );
        if let Some(status) = &page.status {
            builder.push(" AND status = ").push_bind(status.clone());
        }
        if let Some(from_ms) = page.from_ms {
            builder.push(" AND received_at_ms >= ").push_bind(from_ms);
        }
        if let Some(to_ms) = page.to_ms {
            builder.push(" AND received_at_ms < ").push_bind(to_ms);
        }
        if let Some((created_at_ms, call_id)) = &page.cursor {
            builder
                .push(" AND (received_at_ms < ")
                .push_bind(*created_at_ms)
                .push(" OR (received_at_ms = ")
                .push_bind(*created_at_ms)
                .push(" AND ('cursor:' || request_id) < ")
                .push_bind(call_id.clone())
                .push("))");
        }
        builder
            .push(" ORDER BY received_at_ms DESC, request_id DESC LIMIT ")
            .push_bind(i64::try_from(page.limit).unwrap_or(i64::MAX).max(1));
        let rows = builder.build().fetch_all(&self.pool).await?;
        rows.into_iter().map(trace_from_row).collect()
    }

    pub async fn cursor_trace_artifacts(
        &self,
        request_id: &str,
    ) -> Result<Vec<CursorRunTraceArtifact>> {
        let rows = sqlx::query(
            "SELECT seq, artifact_type, source, metadata_json, created_at_ms, digest
             FROM cursor_run_trace_artifacts
             WHERE request_id = ? ORDER BY seq",
        )
        .bind(request_id)
        .fetch_all(&self.pool)
        .await?;
        let mut artifacts = Vec::with_capacity(rows.len());
        for row in rows {
            let seq: i64 = row.try_get("seq")?;
            let blob_id = BlobId::from_bytes(row.try_get("digest")?)?;
            let data = self.get_blob(&blob_id).await?.ok_or_else(|| {
                Error::Store(format!(
                    "trace artifact {request_id}/{seq} references missing object {}",
                    blob_id.to_hex()
                ))
            })?;
            artifacts.push(CursorRunTraceArtifact {
                seq,
                artifact_type: row.try_get("artifact_type")?,
                source: row.try_get("source")?,
                metadata: serde_json::from_str(row.try_get("metadata_json")?)?,
                created_at_ms: row.try_get("created_at_ms")?,
                data,
            });
        }
        Ok(artifacts)
    }
}

pub(super) fn trace_from_row(row: sqlx::sqlite::SqliteRow) -> Result<CursorRunTraceSummary> {
    Ok(CursorRunTraceSummary {
        cursor_http_version: row.try_get("cursor_http_version")?,
        request_id: row.try_get("request_id")?,
        conversation_id: row.try_get("conversation_id")?,
        route: row.try_get("route")?,
        model_id: row.try_get("model_id")?,
        status: row.try_get("status")?,
        request_bytes: row.try_get("request_bytes")?,
        response_bytes: row.try_get("response_bytes")?,
        response_event_count: row.try_get("response_event_count")?,
        http_status: row.try_get("http_status")?,
        received_at_ms: row.try_get("received_at_ms")?,
        first_response_at_ms: row.try_get("first_response_at_ms")?,
        finished_at_ms: row.try_get("finished_at_ms")?,
        error_message: row.try_get("error_message")?,
    })
}

fn as_i64(value: usize) -> i64 {
    value.min(i64::MAX as usize) as i64
}
