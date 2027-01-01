//! A configured model and its authorization identity, independent of credentials.
use crate::{
    model::{ModelConfig, ModelType},
    plugin::{routing::Pool, PluginRegistry},
    storage::Store,
    Result,
};
use control_api::{HarnessClient, RouteEntry, RoutingGroup};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
pub(crate) fn destination(m: &ModelConfig) -> String {
    hex::encode(Sha256::digest(format!(
        "{}\0{}\0{}\0{}\0{}\0{}",
        m.id,
        m.provider_id,
        m.provider_type().as_str(),
        m.base_url,
        m.use_full_url,
        m.model_id
    )))
}
pub(crate) fn entry_for(client: HarnessClient) -> RouteEntry {
    match client {
        HarnessClient::Cursor => RouteEntry::Cursor,
        HarnessClient::Codex => RouteEntry::Codex,
        HarnessClient::ClaudeCode => RouteEntry::ClaudeCode,
        HarnessClient::ClaudeDesktop => RouteEntry::ClaudeDesktop,
    }
}
pub(crate) struct Target {
    pub id: String,
    pub provider_id: String,
    pub label: String,
    pub destination: String,
    pub host: String,
    pub protocol: String,
    pub context: Option<u64>,
    pub limit: Option<u64>,
    pub images: bool,
    pub levels: Vec<String>,
    pub clients: Vec<HarnessClient>,
    pub credential: bool,
    pub pool: Option<Pool>,
}
impl Target {
    pub fn context_budget(&self) -> u64 {
        self.context.unwrap_or(128_000)
    }

    pub fn visible(&self, e: &RouteEntry) -> bool {
        match e {
            RouteEntry::ExternalApi => crate::plugin::allowed_for_external_api(&self.id),
            RouteEntry::GrokCli => self.clients.contains(&HarnessClient::Cursor),
            _ => self.clients.iter().any(|c| entry_for(*c) == *e),
        }
    }
}
pub(crate) struct Catalog {
    children: Vec<RoutingGroup>,
    pub models: HashMap<String, Target>,
}
impl Catalog {
    pub async fn load(
        store: &Store,
        plugins: Option<&PluginRegistry>,
        groups: &[RoutingGroup],
    ) -> Result<Self> {
        let ids: HashSet<_> = groups
            .iter()
            .flat_map(|g| g.members.iter().map(|m| m.model_id.as_str()))
            .collect();
        let mut models = HashMap::new();
        let mut levels: HashMap<_, _> = store
            .providers()
            .await?
            .into_iter()
            .flat_map(|p| p.models)
            .map(|m| (m.id, m.supported_reasoning_levels))
            .collect();
        for a in store
            .models()
            .await?
            .into_iter()
            .filter(|a| ids.contains(a.id.as_str()))
        {
            let host = url::Url::parse(&a.base_url)
                .map(|u| u.origin().ascii_serialization())
                .unwrap_or_default();
            models.insert(
                a.id.clone(),
                Target {
                    destination: destination(&a),
                    protocol: a.provider_type().as_str().to_owned(),
                    limit: a.max_output_tokens(),
                    context: a.context_window_tokens,
                    images: true,
                    levels: levels
                        .remove(&a.id)
                        .filter(|l| !l.is_empty())
                        .unwrap_or_else(|| {
                            if a.reasoning_effort.is_some()
                                || a.anthropic_thinking_effort.is_some()
                                || a.preset_effort.is_some()
                            {
                                DEFAULT_LEVELS.iter().map(|v| v.to_string()).collect()
                            } else {
                                vec![]
                            }
                        }),
                    pool: None,
                    label: format!(
                        "{} / {}",
                        a.group_name.as_deref().unwrap_or("BYOK"),
                        a.display_name
                    ),
                    credential: a.has_secret
                        || matches!(
                            host.as_str(),
                            "http://127.0.0.1:11434" | "http://localhost:11434"
                        ),
                    host,
                    id: a.id,
                    provider_id: a.provider_id,
                    clients: a.visible_clients,
                },
            );
        }
        if let Some(plugins) = plugins.filter(|_| {
            ids.iter()
                .any(|id| crate::plugin::parse_model_id(id).is_some())
        }) {
            for p in plugins.route_models(&ids).await? {
                let m = p.model;
                models.insert(
                    m.id.clone(),
                    Target {
                        destination: p.destination,
                        protocol: "plugin".into(),
                        limit: m.max_output_tokens,
                        context: None,
                        images: m.images,
                        levels: DEFAULT_LEVELS.iter().map(|v| v.to_string()).collect(),
                        pool: p.pool,
                        label: format!(
                            "{} / {} / {}",
                            m.plugin_name, m.provider_id, m.display_name
                        ),
                        credential: true,
                        host: format!("{} · plugin://{}/{}", p.source, m.plugin_id, m.provider_id),
                        id: m.id,
                        provider_id: format!("plugin:{}/{}", m.plugin_id, m.provider_id),
                        clients: m.visible_clients,
                    },
                );
            }
        }
        let children = if groups
            .iter()
            .any(|g| g.members.iter().any(|m| !m.options.source_group.is_empty()))
        {
            store.routing_groups().await?
        } else {
            vec![]
        };
        if let [group] = groups {
            for member in &group.members {
                if let Some(pool) = models
                    .get_mut(&member.model_id)
                    .and_then(|target| target.pool.as_mut())
                {
                    pool.restrict(&member.options.accounts);
                    pool.prioritize(group.strategy);
                }
            }
        }
        Ok(Self { models, children })
    }
    pub fn linked(&self, member: &control_api::RoutingMember, e: &RouteEntry) -> bool {
        let mut current = member;
        for _ in 0..=self.children.len() {
            let opts = &current.options;
            if opts.source_group.is_empty() {
                return true;
            }
            let Some(child) = self.children.iter().find(|c| {
                c.id == opts.source_group
                    && c.enabled
                    && c.revision == opts.source_revision
                    && c.entries.contains(e)
            }) else {
                return false;
            };
            if child.strategy == control_api::RouteStrategy::Manual
                && child.manual_target.as_ref() != Some(&member.model_id)
            {
                return false;
            }
            let Some(next) = child.members.iter().find(|m| {
                m.enabled
                    && m.model_id == member.model_id
                    && self
                        .models
                        .get(&member.model_id)
                        .is_some_and(|target| target.destination == m.destination)
            }) else {
                return false;
            };
            if !next.options.accounts.is_empty()
                && (opts.accounts.is_empty()
                    || !opts
                        .accounts
                        .iter()
                        .all(|a| next.options.accounts.contains(a)))
            {
                return false;
            }
            current = next;
        }
        false
    }
    pub fn eligible<'a>(&'a self, g: &RoutingGroup, e: &RouteEntry) -> Vec<&'a Target> {
        if !g.enabled || !g.entries.contains(e) {
            return vec![];
        }
        g.members
            .iter()
            .filter(|m| m.enabled && self.linked(m, e))
            .filter_map(|m| {
                self.models.get(&m.model_id).filter(|a| {
                    a.destination == m.destination
                        && a.visible(e)
                        && a.pool.as_ref().map_or(m.options.accounts.is_empty(), |p| {
                            p.total > 0
                                && (m.options.accounts.is_empty()
                                    || m.options.accounts.iter().any(|id| p.contains(id)))
                        })
                })
            })
            .collect()
    }
    pub fn published<'a>(&'a self, g: &RoutingGroup, e: &RouteEntry) -> Vec<&'a Target> {
        let mut members = self.eligible(g, e);
        if g.strategy == control_api::RouteStrategy::Manual {
            members.retain(|m| g.manual_target.as_ref() == Some(&m.id));
        }
        members
    }
    pub fn levels(&self, g: &RoutingGroup, members: &[&Target]) -> Vec<String> {
        if !g.policy.effort_levels.is_empty() {
            return g.policy.effort_levels.clone();
        }
        let mut all = members.iter().map(|m| &m.levels);
        let mut common = all.next().cloned().unwrap_or_default();
        for next in all {
            common.retain(|x| next.contains(x));
        }
        common
    }
}
const DEFAULT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

pub(crate) fn group_window(g: &RoutingGroup, members: &[&Target], cursor: bool) -> Option<u64> {
    let windows = members
        .iter()
        .map(|m| {
            if cursor {
                Some(m.context_budget())
            } else {
                m.context
            }
        })
        .collect::<Option<Vec<_>>>();
    if g.policy.context > 0 {
        return Some(
            windows
                .and_then(|w| w.into_iter().max())
                .map_or(g.policy.context, |n| n.min(g.policy.context)),
        );
    }
    let windows = windows?.into_iter();
    if g.policy.largest_context {
        windows.max()
    } else {
        windows.min()
    }
}

pub(crate) struct GroupCapabilities {
    pub images: bool,
    pub levels: Vec<String>,
    pub compact_at: Option<u64>,
}
pub(crate) type Capabilities = HashMap<String, GroupCapabilities>;

// Cursor's catalog requires ModelConfig. Build a credential-free virtual entry.
pub(crate) async fn cursor_groups(
    store: &Store,
    plugins: Option<&PluginRegistry>,
) -> Result<(Vec<ModelConfig>, Capabilities, HashSet<String>)> {
    let groups = store.routing_groups().await?;
    if groups.is_empty() {
        return Ok(Default::default());
    }
    let catalog = Catalog::load(store, plugins, &groups).await?;
    let mut result = vec![];
    let mut capabilities = HashMap::new();
    let mut hidden = HashSet::new();
    for g in groups {
        let ms = catalog.published(&g, &RouteEntry::Cursor);
        if ms.is_empty() {
            continue;
        }
        if g.policy.hide_members {
            hidden.extend(ms.iter().map(|m| m.id.clone()));
        }
        let limit = ms
            .iter()
            .filter_map(|m| m.limit)
            .chain((g.policy.output > 0).then_some(g.policy.output))
            .min();
        let budget = group_window(&g, &ms, true);
        capabilities.insert(
            g.id.clone(),
            GroupCapabilities {
                images: ms.iter().all(|m| m.images),
                levels: catalog.levels(&g, &ms),
                compact_at: (g.policy.compact_at > 0).then_some(g.policy.compact_at),
            },
        );
        result.push(ModelConfig {
            id: g.id,
            model_id: format!("group/{}", g.slug),
            display_name: g.name,
            group_name: Some("Routing groups".into()),
            visible_clients: vec![HarnessClient::Cursor],
            model_type: ModelType::OpenAi,
            context_window_tokens: budget,
            max_completion_tokens: limit,
            anthropic_max_tokens: limit,
            provider_id: String::new(),
            sort_order: 0,
            provider_icon: String::new(),
            base_url: String::new(),
            use_full_url: false,
            has_secret: false,
            tooltip_data: String::new(),
            reasoning_effort: None,
            openai_endpoint: String::new(),
            openai_extra_params_enabled: false,
            openai_extra_params: serde_json::Value::Null,
            custom_headers_enabled: false,
            custom_headers: serde_json::Value::Null,
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: serde_json::Value::Null,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
            preset_context: None,
            preset_effort: None,
            preset_fast: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        });
    }
    Ok((result, capabilities, hidden))
}
