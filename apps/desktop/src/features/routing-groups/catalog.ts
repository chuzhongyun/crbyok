import type { PluginDescriptor, PluginResourceView, RouteEntry, RoutingGroup } from "../../api/generated";
import type { Model } from "../../api/models";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import type { ModelSelectOption } from "../../ui/ModelSelect";
import { entryLabels } from "./routing";

export type ModelChoice = ModelSelectOption & {
  model: string;
  context?: number | null;
  provider: string;
  accounts: PluginResourceView[];
  accountPlugin?: string;
  entries: RouteEntry[];
};
export type EditorProps = { group: RoutingGroup; options: ModelChoice[]; update: (g: RoutingGroup) => void };
export const titleOf = (options: ModelChoice[], id: string) => {
  const o = options.find((x) => x.value === id);
  return o ? o.label + " · " + o.group : id;
};
export function choices(
  models: Model[],
  plugins: PluginDescriptor[],
  locale: Parameters<typeof buildModelSelectOptions>[0]["locale"],
): ModelChoice[] {
  const entries = Object.keys(entryLabels()) as RouteEntry[];
  return buildModelSelectOptions({ models, plugins, locale, includeModelIdInLabel: true }).map((option) => {
    const builtin = models.find((m) => m.id === option.value);
    const plugin = plugins.find((p) => p.providers.some((v) => v.models.some((m) => m.id === option.value)));
    const provider = plugin?.providers.find((v) => v.models.some((m) => m.id === option.value));
    const model = provider?.models.find((m) => m.id === option.value);
    const accounts = plugin?.resources.find((r) => r.type === provider?.resourceType)?.resources ?? [];
    const allowed = new Set<string>(builtin?.visible_clients ?? plugin?.enabledClients ?? entries);
    const upstream = builtin?.model_id ?? model?.modelId;
    const display = builtin?.display_name ?? model?.displayName;
    const label = display && display.toLowerCase() === upstream?.toLowerCase() ? display : option.label;
    return {
      ...option,
      label,
      model: builtin?.model_id ?? model?.modelId ?? option.label,
      context: builtin?.context_window_tokens,
      accounts,
      accountPlugin: provider?.resourceType ? plugin?.id : undefined,
      provider: plugin ? plugin.id + "/" + provider?.id : option.group,
      entries: entries.filter((e) => e === "external_api" || allowed.has(e === "grok_cli" ? "cursor" : e)),
    };
  });
}

export const accountLabel = (options: ModelChoice[], group: RoutingGroup, id: string) => {
  const opt = options.find((o) => o.value === id);
  const restricted = group.members.find((m) => m.model_id === id)?.options?.accounts;
  if (!restricted?.length) return opt?.accounts.length ? t("全部可用账号") : "";
  return restricted
    .map((a) => {
      const i = opt?.accounts.findIndex((x) => x.id === a) ?? -1;
      return i < 0 ? t("不可用") : opt?.accounts[i].displayName || t("账号 {n}", { n: i + 1 });
    })
    .join(" · ");
};
