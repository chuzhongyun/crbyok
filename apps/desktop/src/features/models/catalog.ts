import { isPluginEnabled } from "../../shared/utils/modelProvider";
import type {
  HarnessClient,
  PluginDescriptor,
  PluginProviderDescriptor,
  Provider,
  RoutingGroup,
} from "../../api/generated";
import { effectiveModelClients, normalizeHarnessClients } from "../../shared/utils/modelClients";
import { pluginPage, providerPage } from "../../routes/destinations";
export type ModelRow = {
  id: string;
  name: string;
  source: string;
  origin: string;
  upstream: string;
  image: boolean;
  clients: HarnessClient[];
  issue: string;
  provider?: Provider;
  plugin?: PluginDescriptor;
  channel?: PluginProviderDescriptor;
  groups: RoutingGroup[];
  hiddenByGroup?: boolean;
};

export function modelRows(
  providers: Provider[],
  plugins: PluginDescriptor[],
  groups: RoutingGroup[],
  client?: HarnessClient,
) {
  const rows: ModelRow[] = [];
  const membership = new Map<string, RoutingGroup[]>();
  for (const group of groups)
    for (const member of group.members) {
      const refs = membership.get(member.model_id) ?? [];
      refs.push(group);
      membership.set(member.model_id, refs);
    }
  function add(row: Omit<ModelRow, "groups">) {
    const refs = membership.get(row.id) ?? [];
    const hidden =
      client &&
      refs.find(
        (g) =>
          g.enabled &&
          g.entries.includes(client) &&
          g.policy?.hide_members &&
          (g.strategy !== "manual" || g.manual_target === row.id) &&
          g.members.some((m) => m.enabled && m.model_id === row.id),
      );
    const issue =
      row.issue ||
      (row.image && client && client !== "cursor"
        ? t("仅用于 Cursor 生图")
        : client && !row.clients.includes(client)
          ? t("模型未开放")
          : !row.clients.length
            ? t("已隐藏")
            : hidden && !row.image
              ? t("组内隐藏 · {name}", { name: hidden.name })
              : "");
    rows.push({
      ...row,
      issue,
      groups: refs,
      hiddenByGroup: Boolean(hidden && !row.image && !row.issue && client && row.clients.includes(client)),
    });
  }
  for (const p of providers) {
    const allowed = normalizeHarnessClients(p.enabled_clients);
    for (const m of p.models)
      add({
        id: m.id,
        name: m.display_name || m.model_id,
        source: p.name,
        origin: providerPage(p.id),
        provider: p,
        upstream: m.model_id,
        image: !!m.image_generation,
        clients: effectiveModelClients(allowed, m.visible_clients),
        issue: !p.enabled ? t("已停用") : client && !allowed.includes(client) ? t("供应商未开放") : "",
      });
  }
  for (const p of plugins.filter(isPluginEnabled))
    for (const channel of p.providers) {
      const allowed = normalizeHarnessClients(p.enabledClients);
      for (const m of channel.models)
        add({
          id: m.id,
          name: m.displayName || m.modelId,
          source: p.customName || p.name,
          origin: pluginPage(p.id),
          plugin: p,
          channel,
          upstream: m.modelId,
          image: !!m.imageGeneration,
          clients: effectiveModelClients(allowed, m.visibleClients),
          issue: p.loadError
            ? t("插件加载失败")
            : client && !allowed.includes(client)
              ? t("供应商未开放")
              : !m.enabled
                ? t("模型已停用")
                : channel.resourceType && !channel.configured
                  ? t("检查插件账号")
                  : "",
        });
    }
  return rows;
}
