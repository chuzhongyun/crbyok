use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Action {
    id: Uuid,
    action: String,
    target: Option<Uuid>,
    expected: i64,
    reason: String,
    #[serde(default)]
    amount: i32,
    #[serde(default)]
    message: String,
    confirm: bool,
    #[serde(default)]
    subjects: Vec<Uuid>,
    #[serde(default)]
    revisions: Vec<i64>,
}
impl Action {
    fn validate(&self, a: &Actor) -> Result<()> {
        a.strong()?;
        if !a.admin()
            || (a.role != "owner"
                && matches!(
                    self.action.as_str(),
                    "transfer" | "sign_out_all" | "resume" | "normal" | "open_admission"
                ))
        {
            return Err(Error::Forbidden);
        }
        let size = self.subjects.len();
        if self.revisions.len() != size
            || self.revisions.iter().any(|v| *v < 1)
            || self.subjects.iter().any(Uuid::is_nil)
            || self
                .subjects
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != size
            || (size > 0 && !self.action.starts_with("batch_") && self.action != "transfer")
        {
            return Err(Error::Invalid);
        }
        let valid = match self.action.as_str() {
            "transfer" => {
                size == 1 && self.subjects[0] != a.id && self.target.is_none() && self.amount == 0
            }
            "batch_ban" | "batch_sign_out" | "batch_unban" => {
                (2..=50).contains(&size)
                    && self.target.is_none()
                    && (self.amount == 0
                        || self.action == "batch_ban" && (1..=8760).contains(&self.amount))
            }
            "ban" => self.target.is_some() && (0..=8760).contains(&self.amount),
            "sign_out" | "unban" => self.target.is_some() && self.amount == 0,
            "session_limit" => self.target.is_none() && (1..=720).contains(&self.amount),
            "announcement" => {
                self.target.is_none()
                    && self.amount == 0
                    && self.message.chars().count() <= 240
                    && self
                        .message
                        .chars()
                        .all(|c| c.is_alphanumeric() || " ，。！？、（）-".contains(c))
            }
            "sign_out_all" | "stop" | "resume" | "maintenance" | "normal" | "close_admission"
            | "open_admission" => self.target.is_none() && self.amount == 0,
            _ => false,
        };
        if !valid
            || self.id.is_nil()
            || self.expected <= 0
            || !self.confirm
            || (!self.message.is_empty() && self.action != "announcement")
            || !matches!(
                self.reason.as_str(),
                "abuse" | "security" | "appeal" | "maintenance"
            )
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}
pub(super) async fn submit(
    State(app): App,
    h: HeaderMap,
    Json(q): Json<Action>,
) -> Result<(StatusCode, Json<Value>)> {
    let (mut tx, a) = app.authorize(&h, true).await?;
    q.validate(&a)?;
    let initial =
        if q.action == "sign_out_all" || q.action == "transfer" || q.action.starts_with("batch_") {
            "pending"
        } else {
            "queued"
        };
    let n=sqlx::query("INSERT INTO site.requests(ref,staff,version,action,target,expected,reason,amount,message,status,subjects,revisions) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) ON CONFLICT(ref) DO NOTHING")
 .bind(q.id).bind(a.id).bind(a.version).bind(&q.action).bind(q.target).bind(q.expected).bind(&q.reason).bind(q.amount).bind(&q.message).bind(initial).bind(&q.subjects).bind(&q.revisions).execute(&mut *tx).await?;
    if n.rows_affected() == 1 {
        sqlx::query("INSERT INTO site.audit(actor,role,action,target,reason,request,result) VALUES($1,$2,$3,$4,$5,$6,$7)").bind(a.id).bind(&a.role).bind(&q.action).bind(q.target).bind(&q.reason).bind(q.id).bind(initial).execute(&mut *tx).await?;
    } else {
        sqlx::query("SELECT ref FROM site.requests WHERE ref=$1 AND staff=$2 AND version=$3 AND action=$4 AND target IS NOT DISTINCT FROM $5 AND expected=$6 AND reason=$7 AND amount=$8 AND message=$9 AND subjects=$10 AND revisions=$11")
 .bind(q.id).bind(a.id).bind(a.version).bind(&q.action).bind(q.target).bind(q.expected).bind(&q.reason).bind(q.amount).bind(&q.message).bind(&q.subjects).bind(&q.revisions).fetch_optional(&mut *tx).await?.ok_or(Error::Conflict)?;
    }
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"id":q.id}))))
}
pub(super) async fn status(
    State(app): App,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>> {
    let (mut tx, a) = app.authorize(&h, false).await?;
    if !a.admin() {
        return Err(Error::Forbidden);
    }
    let value=sqlx::query_scalar("SELECT jsonb_build_object('status',CASE WHEN status='pending' AND created<=now()-interval '15 minutes' THEN 'conflict' ELSE status END) FROM site.requests WHERE ref=$1 AND ($2 OR staff=$3 OR reviewer=$3)").bind(id).bind(a.role=="owner").bind(a.id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(value))
}
pub(super) async fn approve(
    State(app): App,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let (mut tx, a) = app.authorize(&h, true).await?;
    a.strong()?;
    if !a.admin() {
        return Err(Error::Forbidden);
    }
    sqlx::query("UPDATE site.requests SET status='queued',reviewer=$1,reviewer_version=$2 WHERE ref=$3 AND staff<>$1 AND status='pending' AND (action='sign_out_all' OR action LIKE 'batch_%' OR (action='transfer' AND subjects[1]=$1)) AND created>now()-interval '15 minutes' RETURNING ref")
 .bind(a.id).bind(a.version).bind(id).fetch_optional(&mut *tx).await?.ok_or(Error::Conflict)?;
    sqlx::query("INSERT INTO site.audit(actor,role,action,request,result) VALUES($1,$2,'approve',$3,'queued')").bind(a.id).bind(a.role).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::ACCEPTED)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StaffChange {
    expected: i64,
    change: String,
    reason: String,
}
pub(super) async fn staff(
    State(app): App,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(q): Json<StaffChange>,
) -> Result<StatusCode> {
    let (mut tx, a) = app.authorize(&h, true).await?;
    a.strong()?;
    if a.role != "owner" || a.id == id {
        return Err(Error::Forbidden);
    }
    let changed: bool = sqlx::query_scalar("SELECT site.manage_staff($1,$2,$3,$4,$5)")
        .bind(a.id)
        .bind(id)
        .bind(q.expected)
        .bind(q.change)
        .bind(q.reason)
        .fetch_one(&mut *tx)
        .await?;
    if !changed {
        return Err(Error::Conflict);
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Decision {
    expected: i64,
    decision: String,
}
pub(super) async fn case(
    State(app): App,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(q): Json<Decision>,
) -> Result<StatusCode> {
    let (mut tx, a) = app.authorize(&h, true).await?;
    a.strong()?;
    if !matches!(
        q.decision.as_str(),
        "review" | "contact" | "upheld" | "accepted"
    ) {
        return Err(Error::Invalid);
    }
    if !(a.admin() || a.role == "support" && q.decision == "review") {
        return Err(Error::Forbidden);
    }
    let target:Uuid=sqlx::query_scalar("UPDATE site.cases SET version=version+1,decision=$1 WHERE ref=$2 AND version=$3 AND (decision IS NULL OR decision='review' AND $1<>'review') RETURNING member")
 .bind(&q.decision).bind(id).bind(q.expected).fetch_optional(&mut *tx).await?.ok_or(Error::Conflict)?;
    sqlx::query("INSERT INTO site.audit(actor,role,action,target,request,result) VALUES($1,$2,'case',$3,$4,$5)").bind(a.id).bind(a.role).bind(target).bind(id).bind(q.decision).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Invite {
    email: String,
    role: String,
}
pub(super) async fn invite(
    State(app): App,
    h: HeaderMap,
    Json(q): Json<Invite>,
) -> Result<StatusCode> {
    let (mut tx, a) = app.authorize(&h, true).await?;
    a.strong()?;
    if a.role != "owner" {
        return Err(Error::Forbidden);
    }
    if !matches!(q.role.as_str(), "admin" | "support" | "auditor")
        || q.email.len() > 254
        || !q
            .email
            .split_once('@')
            .is_some_and(|(l, r)| !l.is_empty() && r.contains('.') && !r.contains('@'))
        || q.email.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(Error::Invalid);
    }
    sqlx::query("INSERT INTO site.invites(email,role,creator,creator_version,kind) VALUES($1,$2,$3,$4,'invite')").bind(q.email).bind(q.role).bind(a.id).bind(a.version).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO site.audit(actor,role,action,result) VALUES($1,$2,'invite','queued')")
        .bind(a.id)
        .bind(a.role)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::ACCEPTED)
}
