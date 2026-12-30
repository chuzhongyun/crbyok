//! Ordered group membership belongs to config. Decisions and bindings are runtime data.
use super::Store;
use crate::{provider::routing::destination, Error, Result};
use control_api::{RouteTrace, RoutingGroup, RoutingMember};
use sqlx::Row;
use std::collections::HashSet;

impl Store {
    /// Exclude deleted public IDs and colliding provider routes from name suggestions.
    pub async fn reserved_group_slugs(&self) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT slug FROM routing_groups WHERE deleted=1
             UNION SELECT lower(pm.model_id) FROM providers p
             JOIN provider_models pm ON p.id=pm.provider_id WHERE lower(p.name)='group'",
        )
        .fetch_all(&self.configuration_pool)
        .await?)
    }

    pub async fn routing_groups(&self) -> Result<Vec<RoutingGroup>> {
        let rows=sqlx::query("SELECT g.id,g.name,g.slug,g.revision,g.entries_json,g.enabled,g.mode,g.policy_json,g.manual_target,coalesce(m.builtin_model_id,m.plugin_model_id) AS model_id,m.weight,m.options_json,m.enabled AS active,m.destination FROM routing_groups g LEFT JOIN routing_group_members m ON m.group_id=g.id WHERE g.deleted=0 ORDER BY json_extract(g.policy_json,'$.pinned') DESC,coalesce(json_extract(g.policy_json,'$.position'),0),g.rowid,m.priority").fetch_all(&self.configuration_pool).await?;
        let mut groups: Vec<RoutingGroup> = vec![];
        for row in rows {
            let id: String = row.try_get("id")?;
            if groups.last().is_none_or(|g| g.id != id) {
                groups.push(RoutingGroup {
                    id,
                    name: row.try_get("name")?,
                    slug: row.try_get("slug")?,
                    revision: row.try_get("revision")?,
                    enabled: row.try_get("enabled")?,
                    entries: serde_json::from_str(row.try_get("entries_json")?)?,
                    strategy: serde_json::from_value(serde_json::Value::String(
                        row.try_get("mode")?,
                    ))?,
                    policy: serde_json::from_str(row.try_get("policy_json")?)?,
                    manual_target: row.try_get("manual_target")?,
                    members: vec![],
                });
            }
            if let Some(model_id) = row.try_get::<Option<String>, _>("model_id")? {
                groups.last_mut().unwrap().members.push(RoutingMember {
                    model_id,
                    weight: row.try_get("weight")?,
                    options: serde_json::from_str(row.try_get("options_json")?)?,
                    enabled: row.try_get("active")?,
                    destination: row.try_get("destination")?,
                });
            }
        }
        Ok(groups)
    }
    pub async fn routing_versions(&self, id: &str) -> Result<Vec<RoutingGroup>> {
        let rows:Vec<String>=sqlx::query_scalar("SELECT snapshot FROM routing_group_versions WHERE group_id=? ORDER BY saved_at_ms DESC LIMIT 15").bind(id).fetch_all(&self.configuration_pool).await?;
        rows.into_iter()
            .map(|s| Ok(serde_json::from_str(&s)?))
            .collect()
    }
    pub async fn routing_group(&self, id: &str) -> Result<RoutingGroup> {
        self.routing_groups()
            .await?
            .into_iter()
            .find(|g| g.id == id)
            .ok_or_else(|| Error::Config("Routing group unavailable".into()))
    }
    pub async fn save_routing_group(
        &self,
        mut g: RoutingGroup,
        expected: Option<&str>,
    ) -> Result<RoutingGroup> {
        let _guard = self.writes.lock().await;
        g.name = g.name.trim().to_owned();
        if g.name.is_empty()
            || g.name.len() > 240
            || g.name.chars().any(char::is_control)
            || g.slug.is_empty()
            || g.slug.len() > 64
            || !g
                .slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || g.members.is_empty()
            || (g.enabled && (g.entries.is_empty() || !g.members.iter().any(|m| m.enabled)))
        {
            return Err(Error::Config(
                "Invalid routing group name, slug, members or entries".into(),
            ));
        }
        let prior = if let Some(version) = expected {
            let previous = self.routing_group(&g.id).await?;
            if previous.revision != version {
                return Err(Error::Config("Routing group changed".into()));
            }
            if previous.slug!=g.slug && sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM service_settings s,json_tree(s.value_json) j WHERE json_valid(s.value_json) AND j.atom=?)").bind(format!("group/{}",previous.slug)).fetch_one(&self.configuration_pool).await?{
                return Err(Error::Config("Group ID in use by a client".into()));
            }
            Some(previous)
        } else {
            g.id = format!("route:{}", uuid::Uuid::new_v4());
            None
        };
        if g.strategy != control_api::RouteStrategy::Manual {
            g.manual_target = None;
        } else if g.enabled
            && !g
                .members
                .iter()
                .any(|m| m.enabled && Some(&m.model_id) == g.manual_target.as_ref())
        {
            return Err(Error::Config("Choose an active manual member".into()));
        }
        let policy = &g.policy;
        if policy.note.chars().count() > 300
            || policy.rules.len() > 128
            || policy.first_token_ms > 600_000
            || policy.wait_ms > 600_000
            || [policy.output, policy.context, policy.compact_at]
                .into_iter()
                .any(|v| v > i32::MAX as u64)
            || (policy.context > 0
                && (policy.compact_at > policy.context || policy.output >= policy.context))
            || (!policy.classifier.is_empty()
                && !g
                    .members
                    .iter()
                    .any(|m| m.enabled && m.model_id == policy.classifier))
            || policy.effort_levels.len() > 7
            || policy.effort_levels.iter().enumerate().any(|(i, v)| {
                !matches!(
                    v.as_str(),
                    "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
                ) || policy.effort_levels[..i].contains(v)
            })
            || policy.concurrency > 1000
            || policy.pattern.len() > 256
            || g.members.len() > 512
        {
            return Err(Error::Config("Invalid routing policy".into()));
        }
        for rule in &policy.rules {
            if rule.targets.is_empty()
                || rule
                    .targets
                    .iter()
                    .any(|id| !g.members.iter().any(|m| m.model_id == *id))
                || (rule.max_input > 0 && rule.max_input < rule.min_input)
                || rule.effort.len() > 64
            {
                return Err(Error::Config("Invalid routing rule or target".into()));
            }
        }
        let groups = self.routing_groups().await?;
        validate_links(&g, &groups)?;
        let active = self.models().await?;
        let mut seen = HashSet::new();
        for m in &mut g.members {
            if !seen.insert(&m.model_id) {
                return Err(Error::Config("Duplicate group member".into()));
            }
            if !(1..=100).contains(&m.weight)
                || m.options.effort.len() > 64
                || m.options.effort_map.len() > 12
                || m.options
                    .effort_map
                    .iter()
                    .any(|(a, b)| a.is_empty() || b.is_empty() || a.len() > 64 || b.len() > 64)
                || m.options.accounts.iter().any(String::is_empty)
            {
                return Err(Error::Config(
                    "Invalid routing member rule or weight".into(),
                ));
            }
            if crate::plugin::parse_model_id(&m.model_id).is_some() {
                if g.enabled && m.enabled && m.destination.is_empty() {
                    return Err(Error::Config("Confirm plugin destination".into()));
                }
                continue;
            }
            let model = active.iter().find(|a| a.id == m.model_id);
            let existing = prior.as_ref().is_some_and(|p| {
                p.members
                    .iter()
                    .any(|old| old.model_id == m.model_id && old.destination == m.destination)
            });
            if model.is_none() && !existing {
                return Err(Error::Config("Choose an enabled text model".into()));
            }
            if let Some(model) = model.filter(|_| g.enabled && m.enabled) {
                if destination(model) != m.destination {
                    return Err(Error::Config(
                        "Confirm the current routing destination".into(),
                    ));
                }
            }
        }
        let mut tx = self.configuration_pool.begin().await?;
        let reserved:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM routing_groups WHERE slug=? AND id<>? UNION ALL SELECT 1 FROM providers p JOIN provider_models pm ON p.id=pm.provider_id WHERE lower(p.name)='group' AND lower(pm.model_id)=?)").bind(&g.slug).bind(&g.id).bind(&g.slug).fetch_one(&mut *tx).await?;
        if reserved {
            return Err(Error::Config("Public model ID is already reserved".into()));
        }
        g.revision = uuid::Uuid::new_v4().to_string();
        let strategy = serde_json::to_value(g.strategy)?;
        if let Some(prev) = prior {
            sqlx::query("INSERT INTO routing_group_versions(group_id,revision,saved_at_ms,snapshot) VALUES(?,?,?,?)")
                .bind(&g.id).bind(&prev.revision).bind(super::now_ms()).bind(serde_json::to_string(&prev)?).execute(&mut *tx).await?;
            sqlx::query("DELETE FROM routing_group_versions WHERE group_id=? AND revision NOT IN (SELECT revision FROM routing_group_versions WHERE group_id=? ORDER BY saved_at_ms DESC LIMIT 15)").bind(&g.id).bind(&g.id).execute(&mut *tx).await?;
        }
        sqlx::query("INSERT INTO routing_groups(id,name,slug,enabled,revision,entries_json,mode,policy_json,manual_target) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET name=excluded.name,slug=excluded.slug,enabled=excluded.enabled,revision=excluded.revision,entries_json=excluded.entries_json,mode=excluded.mode,policy_json=excluded.policy_json,manual_target=excluded.manual_target")
        .bind(&g.id).bind(&g.name).bind(&g.slug).bind(g.enabled).bind(&g.revision).bind(serde_json::to_string(&g.entries)?).bind(strategy.as_str()).bind(serde_json::to_string(&g.policy)?).bind(&g.manual_target).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM routing_group_members WHERE group_id=?")
            .bind(&g.id)
            .execute(&mut *tx)
            .await?;
        for (position, m) in g.members.iter().enumerate() {
            let plugin = crate::plugin::parse_model_id(&m.model_id).is_some();
            sqlx::query("INSERT INTO routing_group_members(group_id,builtin_model_id,plugin_model_id,priority,enabled,destination,weight,options_json) VALUES(?,?,?,?,?,?,?,?)")
            .bind(&g.id).bind((!plugin).then_some(&m.model_id)).bind(plugin.then_some(&m.model_id)).bind(position as i64).bind(m.enabled).bind(&m.destination).bind(m.weight).bind(serde_json::to_string(&m.options)?).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(g)
    }
    pub async fn delete_routing_group(&self, id: &str, expected: &str) -> Result<()> {
        let _guard = self.writes.lock().await;
        let mut tx = self.configuration_pool.begin().await?;
        let g = sqlx::query_scalar::<_, String>(
            "SELECT slug FROM routing_groups WHERE id=? AND revision=? AND deleted=0",
        )
        .bind(id)
        .bind(expected)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::Config("Routing group revision changed".into()))?;
        let refs:Vec<String>=sqlx::query_scalar("SELECT DISTINCT s.setting_key FROM service_settings s,json_tree(s.value_json) j WHERE json_valid(s.value_json) AND j.atom IN (?,?)").bind(id).bind(format!("group/{g}")).fetch_all(&mut *tx).await?;
        if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM routing_group_members WHERE json_extract(options_json,'$.source_group')=?)").bind(id).fetch_one(&mut *tx).await?{
            return Err(Error::Config("Group is referenced by another group".into()));
        }
        if !refs.is_empty() {
            return Err(Error::Config(format!(
                "Group is in use: {}",
                refs.join(", ")
            )));
        }
        sqlx::query("DELETE FROM routing_group_members WHERE group_id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE routing_groups SET deleted=1,enabled=0 WHERE id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn record_route(&self, t: &RouteTrace) -> Result<()> {
        let _guard = self.writes.lock_low().await;
        sqlx::query("INSERT INTO route_requests(id,group_id,started_at_ms,trace_json) VALUES(?,?,?,?) ON CONFLICT(id) DO UPDATE SET trace_json=excluded.trace_json")
        .bind(&t.request_id).bind(&t.group_id).bind(t.started_at_ms).bind(serde_json::to_string(t)?).execute(&self.pool).await?;
        Ok(())
    }
    pub async fn recent_routes(&self, id: &str) -> Result<Vec<RouteTrace>> {
        let rows:Vec<String>=sqlx::query_scalar("SELECT trace_json FROM route_requests WHERE group_id=? ORDER BY started_at_ms DESC LIMIT 50").bind(id).fetch_all(&self.pool).await?;
        rows.into_iter()
            .map(|s| Ok(serde_json::from_str(&s)?))
            .collect()
    }
}

// A linked member must remain in the confirmed child group. Validate the graph
// inside the same config write lock used for the revision check.
fn validate_links(root: &RoutingGroup, groups: &[RoutingGroup]) -> Result<()> {
    let mut pending = vec![root];
    let mut seen = HashSet::new();
    while let Some(g) = pending.pop() {
        if !seen.insert(&g.id) {
            continue;
        }
        for member in &g.members {
            let id = &member.options.source_group;
            if id.is_empty() {
                continue;
            }
            if *id == root.id {
                return Err(Error::Config("Routing group cycle".into()));
            }
            let child = groups
                .iter()
                .find(|v| v.id == *id)
                .ok_or_else(|| Error::Config("Missing linked routing group".into()))?;
            if root.enabled
                && g.id == root.id
                && member.enabled
                && (child.revision != member.options.source_revision
                    || !child.enabled
                    || !child.members.iter().any(|m| {
                        m.model_id == member.model_id
                            && m.enabled
                            && m.destination == member.destination
                    }))
            {
                return Err(Error::Config(
                    "Refresh linked routing group before enabling".into(),
                ));
            }
            pending.push(child);
        }
    }
    Ok(())
}
