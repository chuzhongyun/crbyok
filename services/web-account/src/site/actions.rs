//! The account process applies commands without exposing cleanup or device counts.
use crate::{store::Store, Result};
use sqlx::FromRow;
use uuid::Uuid;
#[derive(FromRow)]
struct Command {
    ref_id: Uuid,
    target: Option<Uuid>,
    action: String,
    expected: i64,
    amount: i32,
    message: String,
    staff: Uuid,
    version: i64,
    reviewer: Option<Uuid>,
    reviewer_version: Option<i64>,
    reason: String,
    valid: bool,
    subjects: Vec<Uuid>,
    revisions: Vec<i64>,
}
impl Store {
    pub async fn consume_site_request(&self) -> Result<bool> {
        let mut tx = self.0.begin().await?;
        let Some(c)=sqlx::query_as::<_,Command>("SELECT ref AS ref_id,subjects,revisions,target,action,expected,amount,message,staff,version,reviewer,reviewer_version,reason,created>now()-interval '15 minutes' AS valid FROM site.requests WHERE status='queued' ORDER BY created LIMIT 1 FOR UPDATE").fetch_optional(&mut *tx).await? else {return Ok(false)};
        let actor: Option<String> = sqlx::query_scalar(
            "SELECT role FROM site.staff WHERE ref=$1 AND enabled AND version=$2 FOR SHARE",
        )
        .bind(c.staff)
        .bind(c.version)
        .fetch_optional(&mut *tx)
        .await?;
        let role = actor.as_deref().unwrap_or("disabled");
        let mut allowed = c.valid
            && (role == "owner"
                || (role == "admin"
                    && !matches!(
                        c.action.as_str(),
                        "transfer" | "resume" | "sign_out_all" | "normal" | "open_admission"
                    )));
        if c.action == "sign_out_all" || c.action == "transfer" || c.action.starts_with("batch_") {
            allowed &=sqlx::query_scalar::<_,Uuid>("SELECT ref FROM site.staff WHERE ref=$1 AND ref<>$2 AND enabled AND version=$3 AND role IN ('owner','admin') FOR SHARE").bind(c.reviewer).bind(c.staff).bind(c.reviewer_version).fetch_optional(&mut *tx).await?.is_some();
        }
        let applied = if !allowed {
            false
        } else if c.action == "transfer" {
            if c.reviewer == Some(c.subjects[0]) && c.reviewer_version == Some(c.revisions[0]) {
                sqlx::query("UPDATE site.staff SET role=CASE WHEN ref=$1 THEN 'admin' ELSE 'owner' END,version=version+1,login_after=floor(extract(epoch FROM now()))::bigint WHERE ref IN ($1,$2)").bind(c.staff).bind(c.subjects[0]).execute(&mut *tx).await?;
                sqlx::query("DELETE FROM site.sessions WHERE staff IN ($1,$2)")
                    .bind(c.staff)
                    .bind(c.subjects[0])
                    .execute(&mut *tx)
                    .await?;
                true
            } else {
                false
            }
        } else if let Some(action) = c.action.strip_prefix("batch_") {
            let count=sqlx::query_scalar::<_,Uuid>("SELECT m.ref FROM site.members m JOIN unnest($1::uuid[],$2::bigint[]) t(id,v) ON m.ref=t.id AND m.version=t.v WHERE m.missing_since IS NULL ORDER BY m.ref FOR UPDATE OF m")
            .bind(&c.subjects).bind(&c.revisions).fetch_all(&mut *tx).await?.len();
            if count != c.subjects.len() {
                false
            } else {
                sqlx::query("UPDATE site.members SET version=version+1,login_after=floor(extract(epoch FROM clock_timestamp()))::bigint,
                banned_until=CASE $2 WHEN 'ban' THEN CASE WHEN $3::int=0 THEN 'infinity'::timestamptz ELSE now()+$3::int*interval '1 hour' END WHEN 'unban' THEN NULL ELSE banned_until END,
                reason=CASE $2 WHEN 'ban' THEN $4 WHEN 'unban' THEN NULL ELSE reason END WHERE ref=ANY($1)")
                .bind(&c.subjects).bind(action).bind(c.amount).bind(&c.reason).execute(&mut *tx).await?;
                sqlx::query("INSERT INTO site.audit(actor,role,action,target,reason,request,result) SELECT $1,$2,$3,ref,$4,$5,'applied' FROM unnest($6::uuid[]) ref")
              .bind(c.staff).bind(role).bind(action).bind(&c.reason).bind(c.ref_id).bind(&c.subjects).execute(&mut *tx).await?;
                true
            }
        } else if let Some(id) = c.target {
            sqlx::query("UPDATE site.members SET version=version+1,
          login_after=floor(extract(epoch FROM clock_timestamp()))::bigint,
          banned_until=CASE $2 WHEN 'ban' THEN CASE WHEN $3=0 THEN 'infinity'::timestamptz ELSE now()+$3*interval '1 hour' END WHEN 'unban' THEN NULL ELSE banned_until END,
          reason=CASE $2 WHEN 'ban' THEN $4 WHEN 'unban' THEN NULL ELSE reason END
          WHERE ref=$1 AND version=$5 AND missing_since IS NULL AND $3 BETWEEN 0 AND 8760")
          .bind(id).bind(&c.action).bind(c.amount).bind(&c.reason).bind(c.expected).execute(&mut *tx).await?.rows_affected()==1
        } else {
            sqlx::query("UPDATE site.settings SET revision=revision+1,
         stopped=CASE $1 WHEN 'stop' THEN true WHEN 'resume' THEN false ELSE stopped END,
         maintenance=CASE $1 WHEN 'maintenance' THEN true WHEN 'normal' THEN false ELSE maintenance END,
         admission_until=CASE $1 WHEN 'close_admission' THEN coalesce(admission_until,now()) WHEN 'open_admission' THEN NULL ELSE admission_until END,
         login_after=CASE WHEN $1 IN ('stop','sign_out_all','session_limit') THEN floor(extract(epoch FROM clock_timestamp()))::bigint ELSE login_after END,
         max_hours=CASE WHEN $1='session_limit' THEN $2 ELSE max_hours END,
         announcement=CASE WHEN $1='announcement' THEN $3 ELSE announcement END
         WHERE revision=$4 AND ($1<>'session_limit' OR $2 BETWEEN 1 AND 720)")
        .bind(&c.action).bind(c.amount).bind(c.message).bind(c.expected).execute(&mut *tx).await?.rows_affected()==1
        };
        let result = if applied { "applied" } else { "conflict" };
        sqlx::query("UPDATE site.requests SET status=$1 WHERE ref=$2")
            .bind(result)
            .bind(c.ref_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO site.audit(actor,role,action,target,reason,request,result) VALUES($1,$2,$3,$4,$5,$6,$7)")
      .bind(c.staff).bind(role).bind(c.action).bind(c.target).bind(c.reason).bind(c.ref_id).bind(result).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(true)
    }
    pub async fn site_worker(self) {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(250));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            for _ in 0..32 {
                match self.consume_site_request().await {
                    Ok(true) => continue,
                    Ok(false) => break,
                    Err(_) => {
                        eprintln!("Site policy unavailable");
                        break;
                    }
                }
            }
        }
    }
}
