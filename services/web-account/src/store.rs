use crate::{auth::Subject, digest, random, Error, Result};
use remote_web_crypto::device::{Device, Role, Trust};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

pub type Tx<'a> = Transaction<'a, Postgres>;

#[derive(Clone)]
pub struct Store(pub PgPool);
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Session {
    pub account_id: Uuid,
    pub browser_id: Option<Uuid>,
    pub global: bool,
    pub epoch: i64,
    pub remembered: bool,
    pub recent: bool,
    pub root: Option<Vec<u8>>,
    pub(crate) digest: Vec<u8>,
}
#[derive(Serialize)]
pub struct Challenge {
    pub account_id: Uuid,
    pub id: Uuid,
    pub epoch: i64,
    pub root: Option<Vec<u8>>,
    pub nonce: [u8; 32],
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub id: Uuid,
    pub label: String,
    pub epoch: i64,
    pub root: [u8; 32],
    pub noise: [u8; 32],
    pub signing: [u8; 32],
    pub proof: Vec<u8>,
    pub response: Vec<u8>,
}
#[derive(Deserialize, Serialize)]
pub struct Machine {
    pub device: Enrollment,
    pub credential: [u8; 32],
    pub revoke: [u8; 32],
}

pub(crate) async fn audit(
    tx: &mut Tx<'_>,
    account: Uuid,
    kind: &str,
    device: Option<Uuid>,
) -> Result<()> {
    sqlx::query("INSERT INTO security_events(account_id,kind,device_id) VALUES($1,$2,$3)")
        .bind(account)
        .bind(kind)
        .bind(device)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub(crate) async fn account(tx: &mut Tx<'_>, sub: &Subject) -> Result<Uuid> {
    sqlx::query_scalar(
        "INSERT INTO accounts(id,issuer,subject) SELECT $1,$2,$3 WHERE site.permitted($2,$3,$4,true)
        ON CONFLICT(issuer,subject) DO UPDATE SET subject=excluded.subject
        WHERE accounts.state='active' AND accounts.login_after<$4
        RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(&sub.issuer)
    .bind(&sub.subject)
    .bind(sub.auth_time)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::Forbidden)
}

impl Store {
    pub async fn migrate(pool: PgPool) -> Result<Self> {
        sqlx::migrate!()
            .run(&pool)
            .await
            .map_err(|_| Error::Unavailable)?;
        Ok(Self(pool))
    }
    pub async fn login(&self, sub: &Subject, remember: bool) -> Result<String> {
        self.login_web(sub, remember, None).await
    }
    pub(crate) async fn login_web(
        &self,
        sub: &Subject,
        remember: bool,
        email: Option<&str>,
    ) -> Result<String> {
        let mut tx = self.0.begin().await?;
        let account = account(&mut tx, sub).await?;
        if let Some(email) = email {
            sqlx::query("UPDATE accounts SET verified_email=$2 WHERE id=$1")
                .bind(account)
                .bind(email)
                .execute(&mut *tx)
                .await?;
        }
        let token = hex::encode(random()?);
        sqlx::query("INSERT INTO web_sessions(id_digest,account_id,session_epoch,auth_time,idle_until,expires_at,remembered)
            SELECT $1,id,session_epoch,$3,now()+interval '7 days',least(to_timestamp($4),now()+interval '30 days'),$5 FROM accounts WHERE id=$2")
            .bind(digest(token.as_bytes())).bind(account).bind(sub.auth_time).bind(if remember{sub.expires}else{sub.expires.min(sub.auth_time+86400)} as f64).bind(remember).execute(&mut *tx).await?;
        audit(&mut tx, account, "login", None).await?;
        tx.commit().await?;
        Ok(token)
    }
    pub async fn session(&self, token: &str) -> Result<Session> {
        sqlx::query_as(
            "SELECT s.account_id,s.browser_id,EXISTS(SELECT 1 FROM browsers b WHERE b.id=s.browser_id AND b.account_id=s.account_id AND b.scope='account' AND b.revoked_at IS NULL) AS global,a.trust_epoch AS epoch, a.trust_public_key AS root,
        (s.auth_time>=extract(epoch from now())-300) AS recent,s.remembered,s.id_digest AS digest
        FROM web_sessions s JOIN accounts a ON a.id=s.account_id
        WHERE s.id_digest=$1 AND s.idle_until>now() AND s.expires_at>now()
        AND s.session_epoch=a.session_epoch AND a.state='active' AND site.permitted(a.issuer,a.subject,s.auth_time,false)",
        )
        .bind(digest(token.as_bytes()))
        .fetch_optional(&self.0)
        .await?
        .ok_or(Error::Unauthorized)
    }
    pub async fn challenge(&self, session: &Session) -> Result<Challenge> {
        let mut tx = self.0.begin().await?;
        lock_remote(&mut tx, session, session.browser_id.is_none()).await?;
        let c = challenge(&mut tx, session.account_id, Some(&session.digest)).await?;
        tx.commit().await?;
        Ok(c)
    }
    pub async fn pending(&self, sub: &Subject) -> Result<Challenge> {
        let mut tx = self.0.begin().await?;
        let id = account(&mut tx, sub).await?;
        let c = challenge(&mut tx, id, None).await?;
        tx.commit().await?;
        Ok(c)
    }
    pub async fn confirm(&self, sub: &Subject, input: &Machine) -> Result<()> {
        let mut tx = self.0.begin().await?;
        let id = account(&mut tx, sub).await?;
        let d = &input.device;
        let credential = digest(&input.credential);
        let revoke = digest(&input.revoke);
        if credential == revoke || input.credential == [0; 32] || input.revoke == [0; 32] {
            return Err(Error::Invalid);
        }
        let duplicate:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bindings WHERE id=$1 AND account_id=$2 AND credential_digest=$3 AND revoke_digest=$4 AND proof=$5 AND revoked_at IS NULL)")
            .bind(d.id).bind(id).bind(&credential).bind(&revoke).bind(&d.proof).fetch_one(&mut *tx).await?;
        if duplicate {
            return Ok(());
        }
        verify(&mut tx, id, None, d).await?;
        sqlx::query(
            "UPDATE accounts SET ever_trusted=true,trust_public_key=$1 WHERE id=$2 AND trust_public_key IS NULL",
        )
        .bind(d.root.as_slice())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO bindings(id,account_id,trust_epoch,noise,signing,proof,label,credential_digest,revoke_digest)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)").bind(d.id).bind(id).bind(d.epoch).bind(d.noise.as_slice()).bind(d.signing.as_slice()).bind(&d.proof).bind(&d.label).bind(credential).bind(revoke).execute(&mut *tx).await?;
        audit(&mut tx, id, "bound", Some(d.id)).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn resume(
        &self,
        s: &Session,
        id: Uuid,
        challenge: Uuid,
        response: &[u8],
    ) -> Result<String> {
        let mut tx = self.0.begin().await?;
        lock_remote(&mut tx, s, false).await?;
        if s.browser_id.is_some() {
            return Err(Error::Conflict);
        }
        let nonce:Vec<u8>=sqlx::query_scalar("DELETE FROM challenges WHERE id=$1 AND session_digest=$2 AND account_id=$3 AND expires_at>now() RETURNING nonce")
            .bind(challenge).bind(&s.digest).bind(s.account_id).fetch_one(&mut *tx).await?;
        let (noise,signing,proof,scope):(Vec<u8>,Vec<u8>,Option<Vec<u8>>,String)=sqlx::query_as("UPDATE browsers SET last_seen=now() WHERE account_id=$1 AND id=$2 AND trust_epoch=$3 AND revoked_at IS NULL RETURNING noise, signing,proof,scope")
            .bind(s.account_id).bind(id).bind(s.epoch).fetch_one(&mut *tx).await?;
        let device = Device {
            trust: Trust {
                account: *s.account_id.as_bytes(),
                epoch: s.epoch as u64,
                root: s
                    .root
                    .as_deref()
                    .and_then(|v| v.try_into().ok())
                    .ok_or(Error::Forbidden)?,
            },
            role: Role::Browser,
            id: *id.as_bytes(),
            noise: noise.try_into().map_err(|_| Error::Forbidden)?,
            signing: signing.try_into().map_err(|_| Error::Forbidden)?,
        };
        if !(match scope.as_str() {
            "account" => proof.as_ref().is_some_and(|p| device.verify(p)),
            "per_binding" => proof.is_none(),
            _ => false,
        }) || !device.verify_response(&nonce.try_into().map_err(|_| Error::Forbidden)?, response)
        {
            return Err(Error::Forbidden);
        }
        let token = hex::encode(random()?);
        sqlx::query("UPDATE web_sessions SET browser_id=$1,id_digest=$2 WHERE id_digest=$3")
            .bind(id)
            .bind(digest(token.as_bytes()))
            .bind(&s.digest)
            .execute(&mut *tx)
            .await?;
        audit(&mut tx, s.account_id, "resumed", Some(id)).await?;
        tx.commit().await?;
        Ok(token)
    }
    pub async fn register(&self, s: &Session, d: &Enrollment) -> Result<String> {
        let mut tx = self.0.begin().await?;
        lock_remote(&mut tx, s, true).await?;
        if s.browser_id.is_some() {
            return Err(Error::Conflict);
        }
        verify(&mut tx, s.account_id, Some(&s.digest), d).await?;
        sqlx::query(
            "INSERT INTO browsers(id,account_id,trust_epoch,noise,signing,proof,label)
            VALUES($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(d.id)
        .bind(s.account_id)
        .bind(d.epoch)
        .bind(d.noise.as_slice())
        .bind(d.signing.as_slice())
        .bind(&d.proof)
        .bind(&d.label)
        .execute(&mut *tx)
        .await?;
        let token = hex::encode(random()?);
        sqlx::query("UPDATE web_sessions SET browser_id=$1,id_digest=$2 WHERE id_digest=$3")
            .bind(d.id)
            .bind(digest(token.as_bytes()))
            .bind(&s.digest)
            .execute(&mut *tx)
            .await?;
        audit(&mut tx, s.account_id, "registered", Some(d.id)).await?;
        tx.commit().await?;
        Ok(token)
    }
    pub async fn list(&self, s: &Session, kind: &str) -> Result<Vec<Value>> {
        if kind == "computers" {
            return Ok(sqlx::query_scalar("SELECT jsonb_build_object('id',b.id,'label',b.label,
            'last_seen',CASE WHEN $2 OR g.id IS NOT NULL THEN b.last_seen END,
            'online',COALESCE(b.last_seen>now()-interval '10 seconds',false) AND NOT b.paused,
            'paused',b.paused,'rtc',b.rtc_v1,'policy',b.policy_version,'can_request',b.browser_grant_v1 AND NOT $2 AND g.id IS NULL,
            'allowed',$2 OR (g.id IS NOT NULL AND b.browser_grant_v1),'grant',g.id)
            FROM bindings b LEFT JOIN browser_grants g ON g.binding_id=b.id AND g.browser_id=$3 AND g.revoked_at IS NULL AND g.trust_epoch=b.trust_epoch
            WHERE b.account_id=$1 AND b.revoked_at IS NULL AND b.trust_epoch=$4 ORDER BY b.label,b.id")
            .bind(s.account_id).bind(s.global).bind(s.browser_id).bind(s.epoch).fetch_all(&self.0).await?);
        }
        if kind == "sessions" {
            return Ok(sqlx::query_scalar("SELECT jsonb_build_object('id',public_ref,'current',id_digest=$2,'auth_time',auth_time,'remembered',remembered,'expires_at',least(idle_until,expires_at)) FROM web_sessions WHERE account_id=$1 AND idle_until>now() AND expires_at>now() ORDER BY id_digest=$2 DESC,auth_time DESC").bind(s.account_id).bind(&s.digest).fetch_all(&self.0).await?);
        }
        if kind == "browsers" {
            return Ok(sqlx::query_scalar("SELECT jsonb_build_object('id',id,'label',label,'scope',scope,'added_at',added_at,'last_seen',last_seen) FROM browsers WHERE account_id=$1 AND revoked_at IS NULL AND ($2 OR $3::uuid IS NULL OR id=$3) ORDER BY added_at").bind(s.account_id).bind(s.global).bind(s.browser_id).fetch_all(&self.0).await?);
        }
        Err(Error::Missing)
    }
}
pub(crate) async fn lock_remote(tx: &mut Tx<'_>, s: &Session, recent: bool) -> Result<()> {
    lock(tx, s, recent).await?;
    let allowed: bool =
        sqlx::query_scalar("SELECT NOT maintenance AND NOT stopped FROM site.settings FOR SHARE")
            .fetch_one(&mut **tx)
            .await?;
    if !allowed {
        return Err(Error::Forbidden);
    }
    Ok(())
}
pub(crate) async fn lock(tx: &mut Tx<'_>, s: &Session, recent: bool) -> Result<()> {
    sqlx::query(
        "SELECT a.id FROM accounts a JOIN web_sessions s ON s.account_id=a.id
        WHERE a.id=$1 AND s.id_digest=$2 AND a.state='active' AND a.session_epoch=s.session_epoch
        AND site.permitted(a.issuer,a.subject,s.auth_time,false) AND s.browser_id IS NOT DISTINCT FROM $5 AND a.trust_epoch=$3 AND s.expires_at>now() AND s.idle_until>now()
        AND (NOT $4 OR s.auth_time>=extract(epoch from now())-300) FOR UPDATE OF a,s",
    )
    .bind(s.account_id)
    .bind(&s.digest)
    .bind(s.epoch)
    .bind(recent)
    .bind(s.browser_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::Forbidden)?;
    Ok(())
}

async fn challenge(
    tx: &mut Tx<'_>,
    account_id: Uuid,
    session: Option<&Vec<u8>>,
) -> Result<Challenge> {
    let (epoch, root): (i64, Option<Vec<u8>>) =
        sqlx::query_as("SELECT trust_epoch,trust_public_key FROM accounts WHERE id=$1")
            .bind(account_id)
            .fetch_one(&mut **tx)
            .await?;
    if session.is_some() && root.is_none() {
        return Err(Error::Conflict);
    }
    let c = Challenge {
        account_id,
        id: Uuid::new_v4(),
        epoch,
        root,
        nonce: random()?,
    };
    sqlx::query(
        "DELETE FROM challenges WHERE account_id=$1 AND (expires_at<=now() OR session_digest=$2)",
    )
    .bind(account_id)
    .bind(session)
    .execute(&mut **tx)
    .await?;
    sqlx::query("INSERT INTO challenges(id,account_id,session_digest,desktop,nonce) SELECT $1,$2,$3,$4,$5 WHERE (SELECT count(*) FROM challenges WHERE account_id=$2)<16 RETURNING id")
        .bind(c.id).bind(account_id).bind(session).bind(session.is_none()).bind(c.nonce.as_slice()).fetch_optional(&mut **tx).await?.ok_or(Error::Limit)?;
    Ok(c)
}
async fn verify(
    tx: &mut Tx<'_>,
    account: Uuid,
    session: Option<&Vec<u8>>,
    d: &Enrollment,
) -> Result<()> {
    if d.label.trim().is_empty()
        || d.label.chars().count() > 64
        || d.label.chars().any(char::is_control)
    {
        return Err(Error::Invalid);
    }
    let nonce:Vec<u8>=sqlx::query_scalar("DELETE FROM challenges c USING accounts a
        WHERE c.id=$1 AND c.account_id=$2 AND a.id=c.account_id AND c.expires_at>now()
          AND c.session_digest IS NOT DISTINCT FROM $3 AND a.trust_epoch=$4
          AND (a.trust_public_key=$5 OR (c.desktop AND a.trust_public_key IS NULL)) RETURNING c.nonce")
        .bind(d.id).bind(account).bind(session).bind(d.epoch).bind(d.root.as_slice()).fetch_optional(&mut **tx).await?.ok_or(Error::Forbidden)?;
    let device = Device {
        trust: Trust {
            account: *account.as_bytes(),
            epoch: d.epoch as u64,
            root: d.root,
        },
        role: if session.is_some() {
            Role::Browser
        } else {
            Role::Desktop
        },
        id: *d.id.as_bytes(),
        noise: d.noise,
        signing: d.signing,
    };
    if !device.verify(&d.proof)
        || !device.verify_response(&nonce.try_into().map_err(|_| Error::Invalid)?, &d.response)
    {
        return Err(Error::Forbidden);
    }
    Ok(())
}

impl Store {
    pub async fn cleanup(&self) -> Result<()> {
        for statement in [
            "DELETE FROM web_sessions w USING accounts a WHERE w.account_id=a.id AND NOT site.permitted(a.issuer,a.subject,w.auth_time,false)",
            "DELETE FROM site.case_sessions WHERE expires<=now()",
            "DELETE FROM site.invites WHERE expires_at<=now()",
            "DELETE FROM site.sessions WHERE idle_until<=now() OR expires_at<=now()",
            "DELETE FROM site.audit WHERE at<now()-interval '180 days'",
            "DELETE FROM browser_requests WHERE expires_ms<extract(epoch from now())*1000-180000",
            "DELETE FROM web_sessions WHERE idle_until<=now() OR expires_at<=now()",
            "DELETE FROM challenges WHERE expires_at<=now()",
            "DELETE FROM connections WHERE expires_at<=now()",
            "DELETE FROM tickets WHERE expires_at<=now()",
            "DELETE FROM security_events WHERE occurred_at<now()-interval '30 days'",
            "DELETE FROM identity_events WHERE received_at<now()-interval '30 days'",
        ] {
            sqlx::query(statement).execute(&self.0).await?;
        }
        Ok(())
    }
}
