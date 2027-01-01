//! Page on the newest event in each group, then read its members in one snapshot.
use super::{
    cursor_traces::trace_from_row,
    llm_calls::{summary_from_row, LLM_CALL_SELECT_COLUMNS},
    CallPageQuery, Store,
};
use crate::{
    model::{CursorRunTraceSummary, LlmCallSummary},
    Result,
};
use sqlx::{QueryBuilder, Sqlite};

#[derive(Default)]
pub(crate) struct CallGroups {
    pub calls: Vec<LlmCallSummary>,
    pub traces: Vec<CursorRunTraceSummary>,
    pub next: Option<(i64, String)>,
}

impl Store {
    // The caller asks for one extra group to determine whether to offer another page.
    pub(crate) async fn call_groups(
        &self,
        page: &CallPageQuery,
        mode: &str,
        client: Option<&str>,
    ) -> Result<CallGroups> {
        let mut query = QueryBuilder::<Sqlite>::new(
            "WITH events AS (
             SELECT created_at_ms, call_id, run_id, conversation_id, model_hash, status,
               CASE
                WHEN call_id GLOB 'harness:codex:*' THEN 'codex'
                WHEN call_id GLOB 'harness:claude-code:*' THEN 'claude_code'
                WHEN call_id GLOB 'harness:claude-desktop:*' THEN 'claude_desktop'
                WHEN call_id GLOB 'acp:panel:*' THEN 'acp_panel'
                WHEN call_id GLOB 'external-api:*' THEN 'external_api'
                WHEN call_id GLOB 'model-test-*' THEN 'model_test'
                ELSE 'cursor' END AS client, 0 AS official, route_request_id
             FROM llm_calls
             UNION ALL
             SELECT received_at_ms, 'cursor:' || request_id, request_id, COALESCE(conversation_id,request_id),
                    NULL, status, 'cursor', 1, NULL
             FROM cursor_run_traces WHERE route='cursor_official'
             ), filtered AS (
             SELECT created_at_ms, call_id, official, client, conversation_id,
                    COALESCE(NULLIF(run_id,''),route_request_id) AS request
             FROM events WHERE 1=1"
        );
        for (column, value) in [
            ("client", client),
            ("model_hash", page.model_hash.as_deref()),
            ("status", page.status.as_deref()),
        ] {
            if let Some(value) = value {
                query
                    .push(" AND ")
                    .push(column)
                    .push(" = ")
                    .push_bind(value);
            }
        }
        if let Some(ms) = page.from_ms {
            query.push(" AND created_at_ms >= ").push_bind(ms);
        }
        if let Some(ms) = page.to_ms {
            query.push(" AND created_at_ms < ").push_bind(ms);
        }
        // SQLite selects the bare timestamp and ID from the row holding the unique MAX.
        query.push(
            ") SELECT created_at_ms, call_id, json_group_array(json_array(official,call_id)),
                    MAX(printf('%020d',created_at_ms)||call_id) AS newest FROM filtered GROUP BY ",
        );
        query.push(match mode {
            "session" => "CASE WHEN trim(conversation_id) <> '' AND conversation_id <> 'unknown' THEN json_array(client,conversation_id) ELSE json_array(call_id) END",
            "request" => "CASE WHEN trim(request) <> '' AND request <> 'unknown' THEN json_array(client,conversation_id,request) ELSE json_array(call_id) END",
            _ => "call_id"
        });
        if let Some((ms, id)) = &page.cursor {
            query
                .push(" HAVING newest < ")
                .push_bind(format!("{ms:020}{id}"));
        }
        query
            .push(" ORDER BY newest DESC LIMIT ")
            .push_bind(page.limit as i64);
        let mut tx = self.pool.begin().await?;
        let mut groups = query
            .build_query_as::<(i64, String, String, String)>()
            .fetch_all(&mut *tx)
            .await?;
        let mut result = CallGroups::default();
        if groups.len() == page.limit {
            groups.pop();
            result.next = groups.last().map(|(ms, id, ..)| (*ms, id.clone()));
        }
        let mut calls = Vec::new();
        let mut traces = Vec::new();
        for (_, _, members, _) in groups {
            for (official, id) in serde_json::from_str::<Vec<(i64, String)>>(&members)? {
                if official == 1 {
                    traces.push(id["cursor:".len()..].to_owned());
                } else {
                    calls.push(id);
                }
            }
        }
        if !calls.is_empty() {
            let sql = format!("SELECT {LLM_CALL_SELECT_COLUMNS} FROM llm_calls WHERE call_id IN (SELECT value FROM json_each(?))");
            result.calls = sqlx::query(&sql)
                .bind(serde_json::to_string(&calls)?)
                .fetch_all(&mut *tx)
                .await?
                .into_iter()
                .map(summary_from_row)
                .collect::<Result<_>>()?;
        }
        if !traces.is_empty() {
            result.traces = sqlx::query("SELECT * FROM cursor_run_traces WHERE request_id IN (SELECT value FROM json_each(?))")
                .bind(serde_json::to_string(&traces)?).fetch_all(&mut *tx).await?.into_iter().map(trace_from_row).collect::<Result<_>>()?;
        }
        tx.commit().await?;
        Ok(result)
    }
}
