//! Provides aggregate data for the control API.
//! Efficient database aggregates for the desktop overview.

pub(super) mod aggregate;
mod rebuild;

use chrono::Utc;
use sqlx::Row;

use crate::{
    model::{
        Overview, OverviewMetrics, OverviewObservedModel, TokenUsageBucket, TokenUsageGranularity,
    },
    Result,
};

use super::Store;

const OVERVIEW_DAYS: u64 = 365;
const MAX_RANGE_BUCKETS: i64 = 60;
const MAX_EXPLICIT_BUCKETS: i64 = 1440;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

impl Store {
    pub async fn overview(
        &self,
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        model_hashes: Option<&str>,
        bucket_ms: Option<i64>,
    ) -> Result<Overview> {
        self.query_overview(start_ms, end_ms, model_hashes, bucket_ms, false)
            .await
    }

    pub(crate) async fn calendar(&self) -> Result<Overview> {
        self.query_overview(None, None, None, None, true).await
    }

    async fn query_overview(
        &self,
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        model_hashes: Option<&str>,
        bucket_ms: Option<i64>,
        calendar: bool,
    ) -> Result<Overview> {
        let started = std::time::Instant::now();
        let (token_usage_granularity, width, series_start, count) =
            token_usage_buckets(start_ms, end_ms, bucket_ms);
        let start = if calendar {
            series_start
        } else {
            start_ms.unwrap_or(i64::MIN)
        };
        let end = if calendar {
            series_start + count * DAY_MS
        } else {
            end_ms.unwrap_or(i64::MAX)
        };
        let (hours, edges) = ranges(start, end, series_start, width, count);
        let mut tx = self.pool.begin().await?;
        let cursor: Option<i64> = sqlx::query_scalar("SELECT through_row FROM overview_rebuild")
            .fetch_optional(&mut *tx)
            .await?;
        let mut sources=vec!["SELECT (hour_ms/?1)*?1 AS bucket, CASE WHEN missing=0 THEN hash END AS model,
            successes,failures,fresh,reads,writes,output,real_calls,latest
            FROM json_each(?2) AS r CROSS JOIN overview_hourly
            WHERE hour_ms>=json_extract(r.value,'$[0]') AND hour_ms<json_extract(r.value,'$[1]')".to_owned(),
            format!("SELECT (created_at_ms/?1)*?1 AS bucket,model_hash AS model,{}
            FROM json_each(?3) AS r CROSS JOIN llm_calls INDEXED BY llm_calls_created
            WHERE created_at_ms>=json_extract(r.value,'$[0]') AND created_at_ms<json_extract(r.value,'$[1]')
            AND llm_calls.rowid<=?4 GROUP BY 1,2",aggregate::facts())];
        if cursor.is_some() {
            sources.push(format!(
                "SELECT (created_at_ms/?1)*?1 AS bucket,model_hash AS model,{}
            FROM llm_calls WHERE rowid>?4 AND created_at_ms>=?6 AND created_at_ms<?7 GROUP BY 1,2",
                aggregate::facts()
            ));
        }
        // The yearly chart only needs daily sums. Keep using the hourly
        // counters maintained in the call transaction and include unprocessed
        // rows during backfill, without joining to historical model details.
        let sql = if calendar {
            format!(
                "WITH parts AS ({})
                SELECT bucket,SUM(successes) AS ok,SUM(failures) AS failed,SUM(fresh) AS input,
                SUM(reads) AS hits,SUM(writes) AS puts,SUM(output) AS out,NULL AS model
                FROM parts GROUP BY bucket",
                sources.join(" UNION ALL ")
            )
        } else {
            format!("WITH parts AS ({}),
          models AS (SELECT model,MAX(latest) AS last_key,SUM(real_calls)=0 AS test_only
             FROM parts WHERE model IS NOT NULL AND model!='' GROUP BY model),
          totals AS (SELECT bucket,SUM(successes) AS ok,SUM(failures) AS failed,SUM(fresh) AS input,
             SUM(reads) AS hits,SUM(writes) AS puts,SUM(output) AS out FROM parts
             WHERE ?5 IS NULL OR model IN (SELECT value FROM json_each(?5)) GROUP BY bucket)
          SELECT bucket,ok,failed,input,hits,puts,out,NULL AS model,NULL AS model_id,NULL AS display_name,
            NULL AS provider_type,NULL AS provider_url,NULL AS test_only,NULL AS last_ms FROM totals
          UNION ALL
          SELECT NULL,NULL,NULL,NULL,NULL,NULL,NULL,m.model,c.model_id,c.display_name,c.provider_type,c.provider_url,m.test_only,c.created_at_ms
          FROM models m JOIN llm_calls c ON c.call_id=substr(m.last_key,21)
          ORDER BY last_ms DESC, model ASC", sources.join(" UNION ALL "))
        };
        let mut query = sqlx::query(&sql)
            .bind(width)
            .bind(serde_json::to_string(&hours)?)
            .bind(serde_json::to_string(&edges)?)
            .bind(cursor.unwrap_or(i64::MAX));
        if !calendar || cursor.is_some() {
            query = query.bind(model_hashes);
        }
        if cursor.is_some() {
            query = query.bind(start).bind(end);
        }
        let rows = query.fetch_all(&mut *tx).await?;
        tx.commit().await?;
        let mut metrics = OverviewMetrics::default();
        let mut observed_models = Vec::new();
        let mut token_usage_series = (0..count)
            .map(|i| TokenUsageBucket {
                bucket_start_ms: series_start.saturating_add(i.saturating_mul(width)),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        tracing::debug!(
            phase = "overview",
            elapsed_ms = started.elapsed().as_millis() as u64,
            rows = rows.len(),
            backfill = cursor.is_some(),
            bounded = start_ms.is_some(),
            "overview query"
        );
        for row in rows {
            if let Some(model_hash) = row.try_get::<Option<String>, _>("model")? {
                observed_models.push(OverviewObservedModel {
                    model_hash,
                    model_id: row.try_get("model_id")?,
                    display_name: row.try_get("display_name")?,
                    provider_type: row.try_get("provider_type")?,
                    provider_url: row.try_get("provider_url")?,
                    test_only: row.try_get("test_only")?,
                });
                continue;
            }
            let bucket_start_ms: i64 = row.try_get("bucket")?;
            let bucket = TokenUsageBucket {
                bucket_start_ms,
                input_tokens: non_negative(row.try_get("input")?),
                cache_read_tokens: non_negative(row.try_get("hits")?),
                cache_write_tokens: non_negative(row.try_get("puts")?),
                output_tokens: non_negative(row.try_get("out")?),
            };
            metrics.successful_calls += row.try_get::<i64, _>("ok")?;
            metrics.failed_calls += row.try_get::<i64, _>("failed")?;
            metrics.input_tokens = metrics.input_tokens.saturating_add(bucket.input_tokens);
            metrics.cache_read_tokens = metrics
                .cache_read_tokens
                .saturating_add(bucket.cache_read_tokens);
            metrics.cache_write_tokens = metrics
                .cache_write_tokens
                .saturating_add(bucket.cache_write_tokens);
            metrics.output_tokens = metrics.output_tokens.saturating_add(bucket.output_tokens);
            if bucket_start_ms >= series_start {
                let index = bucket_start_ms.saturating_sub(series_start) / width;
                if let Some(entry) = token_usage_series.get_mut(index as usize) {
                    *entry = bucket;
                }
            }
        }
        metrics.llm_calls = metrics.successful_calls + metrics.failed_calls;
        metrics.prompt_tokens = saturating_sum(&[
            metrics.input_tokens,
            metrics.cache_read_tokens,
            metrics.cache_write_tokens,
        ]);
        metrics.token_usage = metrics.prompt_tokens.saturating_add(metrics.output_tokens);
        Ok(Overview {
            metrics,
            token_usage_granularity,
            token_usage_series,
            observed_models,
        })
    }
}

type Ranges = Vec<(i64, i64)>;
// Exact partial hours come from the time index. Only split at displayed
// bucket boundaries: earlier history contributes to totals, not to the chart.
fn ranges(start: i64, end: i64, series: i64, width: i64, count: i64) -> (Ranges, Ranges) {
    let mut hours = Vec::new();
    let mut edges = Vec::new();
    let mut from = start;
    let mut split = |to: i64| {
        if from >= to {
            return;
        }
        let lo = if from == i64::MIN {
            from
        } else {
            from.saturating_add((HOUR_MS - from.rem_euclid(HOUR_MS)) % HOUR_MS)
        };
        let hi = if to == i64::MAX {
            to
        } else {
            to.saturating_sub(to.rem_euclid(HOUR_MS))
        };
        if lo >= hi {
            edges.push((from, to));
        } else {
            if from < lo {
                edges.push((from, lo));
            }
            hours.push((lo, hi));
            if hi < to {
                edges.push((hi, to));
            }
        }
        from = to;
    };
    if width % HOUR_MS != 0 {
        for i in 0..=count {
            split(series.saturating_add(i.saturating_mul(width)).min(end));
        }
    }
    split(end);
    (hours, edges)
}

fn token_usage_buckets(
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    requested_bucket_ms: Option<i64>,
) -> (TokenUsageGranularity, i64, i64, i64) {
    if let (Some(start_ms), Some(end_ms)) = (start_ms, end_ms) {
        let duration_ms = end_ms.saturating_sub(start_ms).max(1);
        let explicit_bucket_ms = requested_bucket_ms.filter(|bucket_ms| *bucket_ms >= MINUTE_MS);
        let bucket_ms = explicit_bucket_ms.unwrap_or({
            if duration_ms <= HOUR_MS {
                MINUTE_MS
            } else if duration_ms <= MAX_RANGE_BUCKETS * HOUR_MS {
                HOUR_MS
            } else {
                DAY_MS
            }
        });
        let granularity = if bucket_ms < HOUR_MS {
            TokenUsageGranularity::Minute
        } else if bucket_ms < DAY_MS {
            TokenUsageGranularity::Hour
        } else {
            TokenUsageGranularity::Day
        };
        let max_buckets = if explicit_bucket_ms.is_some() {
            MAX_EXPLICIT_BUCKETS
        } else {
            MAX_RANGE_BUCKETS
        };
        let last_bucket_ms = end_ms.saturating_sub(1).div_euclid(bucket_ms) * bucket_ms;
        let first_bucket_ms = start_ms.div_euclid(bucket_ms) * bucket_ms;
        let bucket_count =
            ((last_bucket_ms - first_bucket_ms).div_euclid(bucket_ms) + 1).clamp(1, max_buckets);
        let series_start_ms =
            last_bucket_ms.saturating_sub((bucket_count - 1).saturating_mul(bucket_ms));
        return (granularity, bucket_ms, series_start_ms, bucket_count);
    }

    let today_start_ms = Utc::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .map(|value| value.and_utc().timestamp_millis())
        .unwrap_or(0);
    let series_start_ms = today_start_ms.saturating_sub(
        i64::try_from(OVERVIEW_DAYS - 1)
            .unwrap_or(0)
            .saturating_mul(DAY_MS),
    );
    (
        TokenUsageGranularity::Day,
        DAY_MS,
        series_start_ms,
        i64::try_from(OVERVIEW_DAYS).unwrap_or(0),
    )
}

fn fresh_input_sql() -> &'static str {
    "CASE
        WHEN request_type = 'anthropic' THEN MAX(0, COALESCE(input_tokens, 0))
        ELSE MAX(0, COALESCE(input_tokens, 0)
            - COALESCE(cache_read_tokens, 0)
            - COALESCE(cache_write_tokens, 0))
     END"
}

fn non_negative(value: i64) -> i64 {
    value.max(0)
}

fn saturating_sum(values: &[i64]) -> i64 {
    values
        .iter()
        .fold(0_i64, |total, value| total.saturating_add(*value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn calendar_uses_daily_totals_and_includes_unprocessed_calls_once() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let now = Utc::now().timestamp_millis();
        let hour = now.div_euclid(HOUR_MS) * HOUR_MS;
        for (at, amount) in [(hour, 7_i64), (hour - 370 * DAY_MS, 55)] {
            sqlx::query("INSERT INTO overview_hourly VALUES (?,0,'m',1,0,?,0,0,0,1,'sample')")
                .bind(at)
                .bind(amount)
                .execute(store.pool())
                .await
                .unwrap();
        }
        let calendar = store.calendar().await.unwrap();
        assert!(calendar.observed_models.is_empty());
        assert_eq!(calendar.token_usage_series.len(), 365);
        assert_eq!(calendar.metrics.input_tokens, 7);
        sqlx::query("INSERT INTO overview_rebuild VALUES (1,0)")
            .execute(store.pool())
            .await
            .unwrap();
        sqlx::query("INSERT INTO llm_calls(call_id,run_id,conversation_id,provider_call_index,provider_type,provider_url,request_type,request_url,model_id,display_name,status,created_at_ms,message_count,tool_count,detailed,output_tokens)
            VALUES('call','run','chat',0,'openai','','responses','','m','m','completed',?,1,0,0,11)")
            .bind(now).execute(store.pool()).await.unwrap();
        let calendar = store.calendar().await.unwrap();
        assert_eq!(calendar.metrics.token_usage, 18);
        assert_eq!(calendar.metrics.llm_calls, 2);
    }
}
