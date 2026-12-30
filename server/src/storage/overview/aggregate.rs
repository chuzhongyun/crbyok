//! The source columns and billing rules are shared by maintenance and range edges.
use super::{fresh_input_sql, HOUR_MS};
use crate::Result;
use sqlx::SqliteConnection;

// The first 20 bytes sort by timestamp. The rest break ties by call id, so
// metadata always comes from a single, deterministic historical snapshot.
pub(super) fn facts() -> String {
    format!(
        "SUM(status='completed') AS successes,
      SUM(status NOT IN ('running','completed')) AS failures,
      SUM({}) AS fresh, SUM(IFNULL(cache_read_tokens,0)) AS reads,
      SUM(IFNULL(cache_write_tokens,0)) AS writes, SUM(IFNULL(output_tokens,0)) AS output,
      SUM(call_id NOT LIKE 'model-test-%') AS real_calls,
      MAX(printf('%020lld',created_at_ms)||call_id) AS latest",
        fresh_input_sql()
    )
}

const MERGE: &str = " ON CONFLICT(hour_ms,missing,hash) DO UPDATE SET
    successes=successes+excluded.successes, failures=failures+excluded.failures,
    fresh=fresh+excluded.fresh, reads=reads+excluded.reads, writes=writes+excluded.writes,
    output=output+excluded.output, real_calls=real_calls+excluded.real_calls,
    latest=MAX(latest,excluded.latest)";

pub(super) fn insert_groups(predicate: &str) -> String {
    format!("INSERT INTO overview_hourly(hour_ms,missing,hash,successes,failures,fresh,reads,writes,output,real_calls,latest)
        SELECT (created_at_ms/{HOUR_MS})*{HOUR_MS},model_hash IS NULL,IFNULL(model_hash,''),{}
        FROM llm_calls WHERE {predicate} GROUP BY 1,2,3 {MERGE}",facts())
}

// A write to the unprocessed suffix is picked up by the backfill transaction.
// A call's timestamp, model and identity never change after insertion.
const TRACKED: &str =
    "rowid<=COALESCE((SELECT through_row FROM overview_rebuild),9223372036854775807)";

pub(in crate::storage) async fn started(c: &mut SqliteConnection, id: &str) -> Result<()> {
    sqlx::query(&insert_groups(&format!("call_id=? AND {TRACKED}")))
        .bind(id)
        .execute(c)
        .await?;
    Ok(())
}

pub(in crate::storage) async fn usage(c: &mut SqliteConnection, id: &str, sign: i64) -> Result<()> {
    sqlx::query(&format!("UPDATE overview_hourly AS h SET
        fresh=h.fresh+?1*({}),reads=h.reads+?1*IFNULL(l.cache_read_tokens,0),
        writes=h.writes+?1*IFNULL(l.cache_write_tokens,0),output=h.output+?1*IFNULL(l.output_tokens,0)
        FROM llm_calls AS l WHERE l.call_id=?2 AND l.{TRACKED}
        AND h.hour_ms=(l.created_at_ms/{HOUR_MS})*{HOUR_MS}
        AND h.missing=(l.model_hash IS NULL) AND h.hash=IFNULL(l.model_hash,'')",fresh_input_sql()))
        .bind(sign).bind(id).execute(c).await?;
    Ok(())
}

pub(in crate::storage) enum Running<'a> {
    Call(&'a str),
    Run(&'a str),
    All,
}
pub(in crate::storage) async fn finish(
    c: &mut SqliteConnection,
    which: Running<'_>,
    status: &str,
) -> Result<()> {
    if status == "running" {
        return Ok(());
    }
    let (predicate, key) = match which {
        Running::Call(id) => ("AND call_id=?2", Some(id)),
        Running::Run(id) => ("AND run_id=?2", Some(id)),
        Running::All => ("", None),
    };
    let sql=format!("UPDATE overview_hourly AS h SET successes=h.successes+(?1='completed')*g.n,
        failures=h.failures+(?1!='completed')*g.n
        FROM (SELECT (created_at_ms/{HOUR_MS})*{HOUR_MS} AS hour, model_hash IS NULL AS absent, IFNULL(model_hash,'') AS model, COUNT(*) AS n
        FROM llm_calls WHERE status='running' {predicate} AND {TRACKED} GROUP BY 1,2,3) AS g
        WHERE h.hour_ms=g.hour AND h.missing=g.absent AND h.hash=g.model");
    let mut q = sqlx::query(&sql).bind(status);
    if let Some(key) = key {
        q = q.bind(key);
    }
    q.execute(c).await?;
    Ok(())
}

pub(in crate::storage) async fn expired(c: &mut SqliteConnection, cutoff: i64) -> Result<()> {
    let hour = cutoff.div_euclid(HOUR_MS) * HOUR_MS;
    sqlx::query("DELETE FROM overview_hourly WHERE hour_ms<=?")
        .bind(hour)
        .execute(&mut *c)
        .await?;
    sqlx::query(&insert_groups(&format!(
        "created_at_ms>=? AND created_at_ms<? AND {TRACKED}"
    )))
    .bind(cutoff)
    .bind(hour + HOUR_MS)
    .execute(c)
    .await?;
    Ok(())
}

pub(in crate::storage) async fn clear(c: &mut SqliteConnection) -> Result<()> {
    sqlx::query("DELETE FROM overview_hourly")
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM overview_rebuild")
        .execute(c)
        .await?;
    Ok(())
}
