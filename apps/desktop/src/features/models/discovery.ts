import { isPluginEnabled } from "../../shared/utils/modelProvider";
import { readLocal, writeLocal } from "../../app/experience";
import { controlApi } from "../../api/client";
import type { PluginDescriptor, Provider } from "../../api/generated";
import { record } from "../history/journal";
import { modelInput } from "./access";
export type Candidate = {
  key: string;
  name: string;
  source: string;
  label: string;
  plugin?: string;
  channel?: string;
  disabled?: boolean;
};
export type Rule = {
  match: "name" | "contains" | "prefix";
  text: string;
  source?: string;
  until: number;
  id: string;
};
export type Rules = {
  ignored: Record<string, number>;
  rules: Rule[];
  allow: Record<string, string[]>;
  modes: Record<string, string>;
};
export const settings = () => readLocal<Rules>("discovery", { ignored: {}, rules: [], allow: {}, modes: {} });
export function saveRules(value: Rules, title: string) {
  const before = JSON.stringify(settings());
  if (!writeLocal("discovery", value)) throw Error(t("无法保存设置"));
  void record(title, { kind: "ignore", before, after: JSON.stringify(value) });
}
function candidate(source: string, label: string, name: string): Candidate {
  return { source, label, name, key: JSON.stringify([source, name]) };
}
export function candidates(providers: Provider[], plugins: PluginDescriptor[]) {
  const items: Candidate[] = [];
  for (const p of providers) {
    const active = new Set(p.models.map((m) => m.model_id));
    for (const name of new Set(p.discovered_models))
      if (!active.has(name)) items.push(candidate(p.id, p.name, name));
  }
  for (const p of plugins.filter(isPluginEnabled))
    for (const channel of p.providers) {
      for (const m of channel.models)
        if (!m.enabled)
          items.push({
            ...candidate(JSON.stringify([p.id, channel.id]), p.customName || p.name, m.modelId),
            plugin: p.id,
            channel: channel.id,
            disabled: !m.pending,
          });
    }
  return items;
}
export function matching(x: Candidate, data: Rules, now: number) {
  const name = x.name.toLowerCase();
  return data.rules.filter((r) => {
    if ((r.until && r.until <= now) || (r.source && r.source !== x.source) || data.allow[x.key]?.includes(r.id))
      return false;
    const text = r.text.toLowerCase();
    return r.match === "name" ? name === text : r.match === "prefix" ? name.startsWith(text) : name.includes(text);
  });
}
export function decision(x: Candidate, d: Rules, now: number) {
  if (d.ignored[x.key] === 0 || d.ignored[x.key] > now) return "ignored";
  const ignored = !!matching(x, d, now).length;
  const auto = d.modes[x.source] === "auto" && !x.disabled;
  return ignored ? (auto ? "conflict" : "ignored") : x.disabled ? "disabled" : auto ? "auto" : "new";
}
export async function addModels(rows: Candidate[]) {
  const done: string[] = [],
    failed: string[] = [];
  for (const source of new Set(rows.map((x) => x.source))) {
    const group = rows.filter((x) => x.source === source);
    if (group[0].plugin) {
      for (const x of group)
        try {
          await controlApi.pluginsSetModelEnabled(x.plugin!, x.channel!, { modelId: x.name, enabled: true });
          done.push(x.key);
        } catch (e) {
          failed.push(x.label + " / " + x.name + " · " + String(e));
        }
      continue;
    }
    try {
      const { items, revision } = await controlApi.providersList(),
        p = items.find((p) => p.id === source);
      if (!p || !p.enabled || group.some((x) => !p.discovered_models.includes(x.name)))
        throw Error(t("配置已改变，请重新预览"));
      const additions = group.filter((x) => !p.models.some((m) => m.model_id === x.name));
      if (additions.length)
        await controlApi.providersSyncModels(source, revision, {
          models: [
            ...p.models.map((m) => ({ model_id: m.model_id, ...modelInput(m) })),
            ...additions.map((x) => ({ model_id: x.name })),
          ],
        });
      done.push(...group.map((x) => x.key));
    } catch (e) {
      failed.push(group[0].label + " · " + String(e));
    }
  }
  void record(t("添加模型") + " · " + done.length + " / " + rows.length);
  return { done, failed };
}
