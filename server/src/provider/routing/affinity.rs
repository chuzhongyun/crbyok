//! Opaque, entry-scoped bindings. A preference may move, a tool or replay binding may not.
use crate::{
    model::{ModelInvocation, ProjectedContent, ProviderReplayState},
    storage::{now_ms, Store},
    Error, Result,
};
use control_api::RouteEntry;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::Arc};
pub(super) type Binding = (String, String, Option<String>);
fn key(entry: &RouteEntry, value: &str) -> String {
    hex::encode(Sha256::digest(format!("{entry:?}\0{value}")))
}
pub(super) struct Affinity<'a> {
    pub store: &'a Store,
    pub group: &'a str,
    pub entry: &'a RouteEntry,
}
// Scope every opaque state to its issuer, including the plugin account. The
// database retains only a fingerprint, never the provider payload itself.
fn replay_id(conversation: &str, state: &ProviderReplayState, owner: &Binding) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(&(
        conversation,
        state,
        owner,
    ))?)))
}

impl Affinity<'_> {
    pub async fn remember_replay(
        &self,
        conversation: &str,
        state: &ProviderReplayState,
        owner: &Binding,
    ) -> Result<()> {
        self.set("replay", &replay_id(conversation, state, owner)?, owner)
            .await
    }

    /// Only adjust the outbound copy, after the real destination and account
    /// are known. A retry must start from the same untouched Cursor history.
    pub async fn project_replay(
        &self,
        attempt: &mut ModelInvocation,
        owner: &Binding,
    ) -> Result<()> {
        let mut states = Vec::new();
        for (i, message) in attempt.request.history.iter().enumerate() {
            if let ProjectedContent::Assistant {
                replay_state: Some(state),
                ..
            } = &message.content
            {
                let id = replay_id(&attempt.conversation_id, state, owner)?;
                states.push((i, key(self.entry, &id)));
            }
        }
        if states.is_empty() {
            return Ok(());
        }
        let keys: Vec<_> = states.iter().map(|(_, id)| id).collect();
        let owned: HashSet<String> = sqlx::query_scalar(
            "SELECT binding_key FROM route_bindings WHERE group_id=? AND scope='replay'
             AND binding_key IN (SELECT value FROM json_each(?))",
        )
        .bind(self.group)
        .bind(serde_json::to_string(&keys)?)
        .fetch_all(self.store.pool())
        .await?
        .into_iter()
        .collect();
        for (index, id) in states {
            if owned.contains(&id) {
                continue;
            }
            let request = Arc::make_mut(&mut attempt.request);
            let message = &mut Arc::make_mut(&mut request.history)[index];
            if let ProjectedContent::Assistant {
                replay_state,
                thinking,
                ..
            } = &mut message.content
            {
                *replay_state = None;
                thinking.clear();
            }
        }
        Ok(())
    }

    pub async fn get(&self, scope: &str, value: &str) -> Result<Option<Binding>> {
        Ok(sqlx::query_as("SELECT model_id,destination,resource_id FROM route_bindings WHERE group_id=? AND scope=? AND binding_key=?")
            .bind(self.group).bind(scope).bind(key(self.entry,value)).fetch_optional(self.store.pool()).await?)
    }
    pub async fn fresh(&self, value: &str) -> Result<bool> {
        Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM route_bindings WHERE group_id=? AND scope='preference' AND binding_key=? AND updated_at_ms>=?)")
        .bind(self.group).bind(key(self.entry,value)).bind(now_ms()-300_000).fetch_one(self.store.pool()).await?)
    }
    pub async fn set(&self, scope: &str, value: &str, b: &Binding) -> Result<()> {
        let _guard = self.store.writes.lock_low().await;
        let result=sqlx::query("INSERT INTO route_bindings(group_id,scope,binding_key,model_id,destination,resource_id,updated_at_ms) VALUES(?,?,?,?,?,?,?) ON CONFLICT(group_id,scope,binding_key) DO UPDATE SET resource_id=excluded.resource_id,model_id=excluded.model_id,destination=excluded.destination,updated_at_ms=excluded.updated_at_ms WHERE excluded.scope IN ('preference','replay') OR (route_bindings.model_id=excluded.model_id AND route_bindings.destination=excluded.destination AND route_bindings.resource_id IS excluded.resource_id)")
            .bind(self.group).bind(scope).bind(key(self.entry,value)).bind(&b.0).bind(&b.1).bind(&b.2).bind(now_ms()).execute(self.store.pool()).await?;
        if result.rows_affected() == 0 {
            return Err(Error::Provider("Conflicting tool or turn binding".into()));
        }
        Ok(())
    }
}
