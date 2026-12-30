use crate::{
    digest,
    store::{audit, lock, Session, Store, Tx},
    Error, Result,
};
use uuid::Uuid;

pub enum Revoke {
    Logout,
    Browser(Uuid),
    Computer(Uuid),
    Sessions,
    Delete,
}
async fn clear_sessions(tx: &mut Tx<'_>, account: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM web_sessions WHERE account_id=$1")
        .bind(account)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM challenges WHERE account_id=$1")
        .bind(account)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE accounts SET session_epoch=session_epoch+1 WHERE id=$1")
        .bind(account)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
async fn unlink(tx: &mut Tx<'_>, account: Uuid, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE bindings SET credential_digest=NULL,revoke_digest=NULL,revoked_at=now(),generation=generation+1
    WHERE account_id=$1 AND id=$2 AND revoked_at IS NULL RETURNING id").bind(account).bind(id).fetch_one(&mut **tx).await?;
    sqlx::query("DELETE FROM connections WHERE binding_id=$1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "UPDATE browser_grants SET revoked_at=now() WHERE binding_id=$1 AND revoked_at IS NULL",
    )
    .bind(id)
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE browser_requests SET state='cancelled' WHERE binding_id=$1 AND state IN ('pending','approved')").bind(id).execute(&mut **tx).await?;
    audit(tx, account, "removed", Some(id)).await
}
impl Store {
    pub async fn revoke(&self, s: &Session, action: Revoke) -> Result<()> {
        let mut tx = self.0.begin().await?;
        let account = s.account_id;
        lock(&mut tx, s, !matches!(action, Revoke::Logout)).await?;
        let action = match (action, s.browser_id) {
            (Revoke::Logout, Some(id)) => Revoke::Browser(id),
            (op, _) => op,
        };
        match action {
            Revoke::Browser(id) => {
                if !s.global && s.browser_id != Some(id) {
                    return Err(Error::Forbidden);
                }
                sqlx::query("UPDATE browser_grants SET revoked_at=now() WHERE account_id=$1 AND browser_id=$2 AND revoked_at IS NULL").bind(account).bind(id).execute(&mut *tx).await?;
                sqlx::query("UPDATE browsers SET revoked_at=now() WHERE account_id=$1 AND id=$2 AND revoked_at IS NULL RETURNING id")
                .bind(account).bind(id).fetch_one(&mut *tx).await?;
                sqlx::query("DELETE FROM web_sessions WHERE account_id=$1 AND browser_id=$2")
                    .bind(account)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                audit(&mut tx, account, "browser_revoked", Some(id)).await?;
            }
            Revoke::Computer(_) if !s.global => return Err(Error::Forbidden),
            Revoke::Computer(id) => unlink(&mut tx, account, id).await?,
            Revoke::Logout => {
                sqlx::query("DELETE FROM web_sessions WHERE id_digest=$1")
                    .bind(&s.digest)
                    .execute(&mut *tx)
                    .await?;
                audit(&mut tx, account, "logout", None).await?;
            }
            Revoke::Sessions => {
                clear_sessions(&mut tx, account).await?;
                audit(&mut tx, account, "logout_all", None).await?;
            }
            Revoke::Delete => {
                clear_sessions(&mut tx, account).await?;
                sqlx::query("UPDATE accounts SET state='deleted',nickname='',verified_email=NULL,locale=NULL,theme=NULL,trust_public_key=NULL,trust_epoch=trust_epoch+1 WHERE id=$1").bind(account).execute(&mut *tx).await?;
                for table in ["bindings", "browsers", "security_events"] {
                    sqlx::query(&format!("DELETE FROM {table} WHERE account_id=$1"))
                        .bind(account)
                        .execute(&mut *tx)
                        .await?;
                }
            }
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn unlink(&self, id: Uuid, revocation_key: &[u8; 32]) -> Result<()> {
        let mut tx = self.0.begin().await?;
        let account:Uuid=sqlx::query_scalar("SELECT a.id FROM accounts a JOIN bindings b ON b.account_id=a.id WHERE b.id=$1 AND b.revoke_digest=$2 FOR UPDATE OF a")
            .bind(id).bind(digest(revocation_key)).fetch_one(&mut *tx).await?;
        unlink(&mut tx, account, id).await?;
        tx.commit().await?;
        Ok(())
    }

    // Client persists both keys before calling. Retrying the same rotation
    // after losing the response is safe, old credentials cannot rotate anew.
    pub async fn rotate(&self, id: Uuid, old: &[u8; 32], new: &[u8; 32]) -> Result<()> {
        if new == old || *new == [0; 32] {
            return Err(Error::Invalid);
        }
        sqlx::query(
            "UPDATE bindings b SET credential_digest=$3 FROM accounts a
            WHERE b.id=$1 AND b.account_id=a.id AND a.state='active' AND site.permitted(a.issuer,a.subject,NULL,true) AND b.revoked_at IS NULL
            AND b.credential_digest IN ($2,$3) AND b.revoke_digest<>$3 RETURNING b.id",
        )
        .bind(id)
        .bind(digest(old))
        .bind(digest(new))
        .fetch_one(&self.0)
        .await?;
        Ok(())
    }

    // Called by authenticated provider event ingestion only.
    pub async fn freeze(&self, issuer: &str, subject: &str, event_id: &str) -> Result<()> {
        self.freeze_at(issuer, subject, event_id, None).await
    }
    pub(crate) async fn freeze_at(
        &self,
        issuer: &str,
        subject: &str,
        event_id: &str,
        occurred_ms: Option<i64>,
    ) -> Result<()> {
        let mut tx = self.0.begin().await?;
        let event =
            sqlx::query("INSERT INTO identity_events(event_id) VALUES($1) ON CONFLICT DO NOTHING")
                .bind(event_id)
                .execute(&mut *tx)
                .await?;
        if event.rows_affected() == 0 {
            return Ok(());
        }
        let id:Option<Uuid>=sqlx::query_scalar("UPDATE accounts SET state='frozen',login_after=floor(extract(epoch FROM now()))::bigint WHERE issuer=$1 AND subject=$2 AND state<>'deleted' AND ($3::bigint IS NULL OR (created_at<=to_timestamp($3::bigint/1000.0) AND login_after*1000<$3::bigint)) RETURNING id").bind(issuer).bind(subject).bind(occurred_ms).fetch_optional(&mut *tx).await?;
        if let Some(id) = id {
            clear_sessions(&mut tx, id).await?;
            audit(&mut tx, id, "frozen", None).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub async fn reset_trust(
        &self,
        sub: &crate::auth::Subject,
        binding: Uuid,
        credential: &[u8; 32],
    ) -> Result<()> {
        let mut tx = self.0.begin().await?;
        // A fresh desktop login alone must not reset trust for existing machines.
        sqlx::query("SELECT a.id FROM accounts a JOIN bindings b ON a.id=b.account_id WHERE a.issuer=$1 AND a.subject=$2 AND a.state<>'deleted' AND a.trust_epoch=b.trust_epoch AND b.id=$3 AND b.credential_digest=$4 AND b.revoked_at IS NULL FOR UPDATE OF a,b")
        .bind(&sub.issuer).bind(&sub.subject).bind(binding).bind(digest(credential)).fetch_one(&mut *tx).await?;
        let id:Uuid=sqlx::query_scalar("UPDATE accounts SET trust_epoch=trust_epoch+1, trust_public_key=NULL, state='active',login_after=floor(extract(epoch FROM now()))::bigint
            WHERE issuer=$1 AND subject=$2 AND state<>'deleted' AND site.permitted(issuer,subject,$3,false) AND login_after<$3 AND $3>=extract(epoch FROM now())-300 RETURNING id")
            .bind(&sub.issuer).bind(&sub.subject).bind(sub.auth_time).fetch_one(&mut *tx).await?;
        clear_sessions(&mut tx, id).await?;
        sqlx::query("UPDATE bindings SET credential_digest=NULL,revoke_digest=NULL,revoked_at=now() WHERE account_id=$1 AND revoked_at IS NULL").bind(id).execute(&mut *tx).await?;
        sqlx::query(
            "UPDATE browsers SET revoked_at=now() WHERE account_id=$1 AND revoked_at IS NULL",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE browser_grants SET revoked_at=now() WHERE account_id=$1 AND revoked_at IS NULL",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        audit(&mut tx, id, "identity_reset", None).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn invalidate_restored_database(&self) -> Result<()> {
        let mut tx = self.0.begin().await?;
        sqlx::query("UPDATE accounts SET state='frozen',session_epoch=session_epoch+1,login_after=floor(extract(epoch FROM now()))::bigint WHERE state<>'deleted'").execute(&mut *tx).await?;
        sqlx::query("UPDATE site.invites SET consumed=true,email='' WHERE NOT consumed")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM site.case_sessions")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM site.sessions")
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE site.settings SET staff_synced=NULL,synced=NULL")
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE site.requests SET status='conflict' WHERE status IN ('pending','queued')",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM web_sessions")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM challenges")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}
