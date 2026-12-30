use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Search {
    email: Option<String>,
    member: Option<Uuid>,
    before: Option<Uuid>,
    verified: Option<bool>,
    banned: Option<bool>,
    from: Option<i64>,
    until: Option<i64>,
}
pub(super) async fn search(
    State(app): App,
    h: HeaderMap,
    Json(q): Json<Search>,
) -> Result<Json<Vec<Value>>> {
    let (mut tx, a) = app.authorize(&h, true).await?;
    if !a.admin()
        && !(a.role == "support" && (q.email.is_some() || q.member.is_some()) && q.before.is_none())
    {
        return Err(Error::Forbidden);
    }
    if q.email
        .as_ref()
        .is_some_and(|e| e.len() > 320 || !e.contains('@'))
        || (q.email.is_some() && q.member.is_some())
        || [q.from, q.until]
            .into_iter()
            .flatten()
            .any(|v| !(0..=4102444800).contains(&v))
    {
        return Err(Error::Invalid);
    }
    if !sqlx::query_scalar::<_, bool>("SELECT fresh FROM site.health")
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(Error::Unavailable);
    }
    let rows=sqlx::query_scalar("SELECT jsonb_build_object('id',ref,'email',masked,'registered',registered,'verified',verified,'banned',banned,'reason',reason,'version',version)
 FROM site.directory WHERE ($1::text IS NULL OR ref IN (SELECT site.lookup($1))) AND ($2::uuid IS NULL OR ref=$2)
 AND ($3::uuid IS NULL OR ref>$3) AND ($4::boolean IS NULL OR verified=$4) AND ($5::boolean IS NULL OR banned=$5)
 AND ($6::bigint IS NULL OR registered>=to_timestamp($6)) AND ($7::bigint IS NULL OR registered<to_timestamp($7))
 ORDER BY ref LIMIT $8")
 .bind(q.email).bind(q.member).bind(q.before).bind(q.verified).bind(q.banned).bind(q.from).bind(q.until).bind(if a.admin(){51_i64}else{1}).fetch_all(&mut *tx).await?;
    sqlx::query("INSERT INTO site.audit(actor,role,action,target,result) VALUES($1,$2,'search',$3,'viewed')").bind(a.id).bind(a.role).bind(q.member).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(rows))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reason {
    reason: String,
}
pub(super) async fn reveal(
    State(app): App,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(q): Json<Reason>,
) -> Result<Json<Value>> {
    let (mut tx, a) = app.authorize(&h, true).await?;
    a.strong()?;
    if !a.admin() || !matches!(q.reason.as_str(), "appeal" | "abuse" | "security") {
        return Err(Error::Forbidden);
    }
    let email: String =
        sqlx::query_scalar("SELECT site.reveal($1,$2,$3) FROM site.health WHERE fresh")
            .bind(a.id)
            .bind(id)
            .bind(q.reason)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    Ok(Json(json!({"email":email})))
}
async fn audit(tx: &mut crate::store::Tx<'_>, a: &Actor) -> Result<Value> {
    Ok(Value::Array(sqlx::query_scalar("SELECT jsonb_build_object('actor',actor,'role',role,'action',action,'target',target,'reason',reason,'request',request,'result',result,'at',at) FROM site.audit WHERE ($1 OR (actor=$2 AND ($3 OR action='case'))) ORDER BY at DESC LIMIT 100")
 .bind(matches!(a.role.as_str(),"owner"|"auditor")).bind(a.id).bind(a.admin()).fetch_all(&mut **tx).await?))
}
pub(super) async fn export(
    State(app): App,
    h: HeaderMap,
    Json(q): Json<Reason>,
) -> Result<Json<Value>> {
    let (mut tx, a) = app.authorize(&h, true).await?;
    a.strong()?;
    if !matches!(a.role.as_str(), "owner" | "auditor")
        || !matches!(q.reason.as_str(), "appeal" | "security")
    {
        return Err(Error::Forbidden);
    }
    let result = audit(&mut tx, &a).await?;
    sqlx::query("INSERT INTO site.audit(actor,role,action,reason,result) VALUES($1,$2,'export',$3,'exported')").bind(a.id).bind(a.role).bind(q.reason).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(result))
}
pub(super) async fn summary(
    State(app): App,
    h: HeaderMap,
    Path(view): Path<String>,
) -> Result<Json<Value>> {
    let (mut tx, a) = app.authorize(&h, false).await?;
    let result=match view.as_str(){
 "health"|"policies"=>sqlx::query_scalar("SELECT to_jsonb(h) FROM site.health h").fetch_one(&mut *tx).await?,
 "overview"=>sqlx::query_scalar("SELECT jsonb_build_object('registered',count(*),'verified',count(*) FILTER(WHERE verified),'banned',count(*) FILTER(WHERE banned),'week',count(*) FILTER(WHERE registered>=now()-interval '7 days')) FROM site.directory HAVING (SELECT fresh FROM site.health)").fetch_optional(&mut *tx).await?.ok_or(Error::Unavailable)?,
 "audit"=>audit(&mut tx,&a).await?,
 "staff" if a.role=="owner"=>Value::Array(sqlx::query_scalar("SELECT jsonb_build_object('id',ref,'role',role,'enabled',enabled,'version',version) FROM site.staff ORDER BY ref LIMIT 100").fetch_all(&mut *tx).await?),
 "approvals" if a.admin()=>Value::Array(sqlx::query_scalar("SELECT jsonb_build_object('id',ref,'actor',staff,'action',action,'reason',reason,'expected',expected,'subjects',subjects,'amount',amount) FROM site.requests WHERE status='pending' AND created>now()-interval '15 minutes' ORDER BY created LIMIT 100").fetch_all(&mut *tx).await?),
 "cases" if a.role!="auditor"=>Value::Array(sqlx::query_scalar("SELECT jsonb_build_object('id',ref,'member',member,'reason',reason,'decision',decision,'version',version) FROM site.cases ORDER BY created DESC LIMIT 100").fetch_all(&mut *tx).await?),
 _=>return Err(Error::Forbidden)};
    tx.commit().await?;
    Ok(Json(result))
}
