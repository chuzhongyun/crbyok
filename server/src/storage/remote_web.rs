use super::{now_ms, Store};
use crate::{remote::access::WebGrant, Error, Result};
use sqlx::Row;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBinding {
    pub id: String,
    pub account: String,
    pub issuer: String,
    pub origin: String,
    pub desktop: String,
    pub label: String,
    pub root: [u8; 32],
    pub epoch: i64,
    pub proof: Vec<u8>,
    pub state: String,
    pub grant: WebGrant,
    pub version: i64,
}
fn invalid() -> Error {
    Error::Store("Invalid Web account binding".into())
}
fn valid(g: &WebGrant) -> bool {
    !g.roots.is_empty() && g.roots.iter().all(|x| !x.is_empty() && x.trim() == x)
}
impl Store {
    pub async fn web_binding(&self) -> Result<Option<WebBinding>> {
        let Some(r) = sqlx::query("SELECT * FROM remote_web_binding WHERE singleton=1")
            .fetch_optional(&self.configuration_pool)
            .await?
        else {
            return Ok(None);
        };
        let b = WebBinding {
            id: r.try_get("binding_id")?,
            account: r.try_get("account_id")?,
            issuer: r.try_get("issuer")?,
            origin: r.try_get("origin")?,
            desktop: r.try_get("desktop_id")?,
            label: r.try_get("label")?,
            root: r
                .try_get::<Vec<u8>, _>("trust_public_key")?
                .try_into()
                .map_err(|_| invalid())?,
            epoch: r.try_get("trust_epoch")?,
            proof: r.try_get("public_proof")?,
            state: r.try_get("state")?,
            grant: serde_json::from_str(r.try_get("grant_json")?)?,
            version: r.try_get("policy_version")?,
        };
        if !valid(&b.grant) {
            return Err(invalid());
        }
        Ok(Some(b))
    }
    pub async fn begin_web_binding(&self, b: &WebBinding) -> Result<()> {
        if !valid(&b.grant)
            || b.label.trim().is_empty()
            || b.label.chars().count() > 64
            || b.epoch < 1
            || b.version != 1
            || b.state != "pending"
        {
            return Err(invalid());
        }
        let _guard = self.writes.lock().await;
        sqlx::query("INSERT INTO remote_web_binding(singleton,binding_id,account_id,issuer,origin,desktop_id,label,trust_public_key,trust_epoch,public_proof,state,consent_at,grant_json,policy_version) VALUES(1,?,?,?,?,?,?,?,?,?,'pending',?,?,1)")
 .bind(&b.id).bind(&b.account).bind(&b.issuer).bind(&b.origin).bind(&b.desktop).bind(&b.label).bind(b.root.as_slice()).bind(b.epoch).bind(&b.proof).bind(now_ms()).bind(serde_json::to_string(&b.grant)?).execute(&self.configuration_pool).await?;
        Ok(())
    }
    pub async fn confirm_web_binding(&self, id: &str) -> Result<()> {
        let _guard = self.writes.lock().await;
        sqlx::query("UPDATE remote_web_binding SET state='active' WHERE binding_id=? AND state='pending' RETURNING singleton").bind(id).fetch_one(&self.configuration_pool).await?;
        Ok(())
    }
    pub async fn pause_web(&self, paused: bool) -> Result<bool> {
        let _guard = self.writes.lock().await;
        Ok(sqlx::query("UPDATE remote_web_binding SET state=?,consent_at=?,policy_version=policy_version+1 WHERE state<>'pending'").bind(if paused{"paused"}else{"active"}).bind(if paused{0}else{now_ms()}).execute(&self.configuration_pool).await?.rows_affected()==1)
    }
    pub async fn change_web_policy(
        &self,
        id: &str,
        version: i64,
        grant: &WebGrant,
    ) -> Result<bool> {
        if !valid(grant) {
            return Err(invalid());
        }
        let _guard = self.writes.lock().await;
        Ok(sqlx::query("UPDATE remote_web_binding SET grant_json=?,policy_version=policy_version+1 WHERE binding_id=? AND policy_version=? AND state<>'pending'").bind(serde_json::to_string(grant)?).bind(id).bind(version).execute(&self.configuration_pool).await?.rows_affected()==1)
    }
    pub async fn retire_web_binding(&self, id: &str, notify: bool) -> Result<()> {
        let _guard = self.writes.lock().await;
        let mut tx = self.configuration_pool.begin().await?;
        if notify {
            sqlx::query("INSERT OR IGNORE INTO remote_web_revocations(binding_id,origin) SELECT binding_id,origin FROM remote_web_binding WHERE binding_id=?").bind(id).execute(&mut *tx).await?;
        }
        sqlx::query("DELETE FROM remote_web_binding WHERE binding_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn pending_web_revocations(&self) -> Result<Vec<(String, String)>> {
        Ok(
            sqlx::query_as("SELECT binding_id,origin FROM remote_web_revocations")
                .fetch_all(&self.configuration_pool)
                .await?,
        )
    }
    pub(crate) async fn finish_web_revocation(&self, id: &str) -> Result<()> {
        let _guard = self.writes.lock().await;
        sqlx::query("DELETE FROM remote_web_revocations WHERE binding_id=?")
            .bind(id)
            .execute(&self.configuration_pool)
            .await?;
        Ok(())
    }
}
