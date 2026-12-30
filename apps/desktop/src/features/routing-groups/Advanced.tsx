import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { controlApi } from "../../api/client";
import type { RouteEntry, RouteStrategy, RouteTrace, RoutingGroup } from "../../api/generated";
import { topicKey } from "../../api/keys";
import { useApiScope } from "../../app/ApiScope";
import { Button } from "../../ui/Button";
import { Select } from "../../ui/Select";
import { Checkbox } from "../../ui/Checkbox";
import { FormField, TextInput } from "../../ui/FormControls";
import { ModelSelect } from "../../ui/ModelSelect";
import {
  entryLabels,
  matchesPattern,
  previewInput,
  reasonLabel,
  selectMembers,
  strategyOptions,
  withMembers,
} from "./routing";
import type { EditorProps } from "./catalog";
import s from "./RoutingGroupsPage.module.scss";

import { GatewayField, PolicyFields } from "./PolicyFields";

function Plan({
  group,
  entry,
  setEntry,
  recent,
}: {
  group: RoutingGroup;
  entry: RouteEntry;
  setEntry: (e: RouteEntry) => void;
  recent: RouteTrace[];
}) {
  const scope = useApiScope();
  const [sample, setSample] = useState("");
  const traces = recent.filter((t) => t.features && !t.test);
  const trace = traces.find((t) => t.request_id === sample);
  const input = { ...previewInput(group, trace?.entry ?? entry), ...trace?.features };
  const key = JSON.stringify(input);
  const [debounced, setDebounced] = useState(key);
  useEffect(() => {
    const timer = setTimeout(() => setDebounced(key), 180);
    return () => clearTimeout(timer);
  }, [key]);
  const query = useQuery({
    queryKey: [...topicKey(scope, "models"), "plan", debounced],
    enabled: !!group.members.length && debounced === key,
    queryFn: ({ signal }) => controlApi.routingGroupsPreview(JSON.parse(debounced), { signal }),
    gcTime: 0,
    refetchInterval: 10000,
  });
  const labels = entryLabels();
  const rows = debounced === key ? (query.data?.rows ?? []) : [];
  const total = group.members.reduce((sum, m) => sum + (m.enabled ? (m.weight ?? 1) : 0), 0);
  if (!group.members.length) return null;
  return (
    <div className={s.block}>
      <div className={s.line}>
        <strong>{trace ? t("用最近请求试算") : t("预计顺序")}</strong>
        {group.entries.length > 1 && !trace && (
          <Select
            ariaLabel={t("客户端")}
            value={entry}
            options={group.entries.map((value) => ({ value, label: labels[value] }))}
            onChange={(v) => setEntry(v as RouteEntry)}
          />
        )}
        {traces.length > 0 && (
          <Select
            ariaLabel={t("用最近请求试算")}
            variant="toolbar"
            value={sample}
            options={[
              { value: "", label: t("新回合") },
              ...traces.map((v) => ({
                value: v.request_id,
                label: new Date(v.started_at_ms).toLocaleString() + " · " + labels[v.entry],
              })),
            ]}
            onChange={setSample}
          />
        )}
      </div>
      {query.isError && <span role="alert">{query.error.message}</span>}
      {rows.map((r) => (
        <div className={s.line} key={r.model_id}>
          <span className={r.reason === "ready" ? s.green : s.note}>{r.rank ?? "–"}</span>
          <span className={s.summary}>{r.label}</span>
          {r.matched_rule != null && (
            <span>
              {t("规则")} {r.matched_rule}
            </span>
          )}
          {group.strategy === "weighted" && r.rank != null && total > 0 && (
            <span>
              {Math.round((100 * (group.members.find((m) => m.model_id === r.model_id)?.weight ?? 1)) / total)}%
            </span>
          )}
          {r.quota_percent != null && (
            <span>
              {t("剩余额度")} · {r.quota_percent}%
            </span>
          )}
          {r.accounts_total != null && (
            <span className={s.note}>
              {t("可用账号 {ready}/{total}", { ready: r.accounts_ready ?? 0, total: r.accounts_total })}
            </span>
          )}
          <span className={s.note}>
            {reasonLabel(r.reason)} {r.cooldown_seconds ? r.cooldown_seconds + " s" : ""}
          </span>
        </div>
      ))}
      {rows.some((r) => r.missing_metric) && (
        <span className={s.note}>{t("缺少可比较的数据，保留列表顺序。")}</span>
      )}
      <span className={s.note}>
        {trace ? t("只使用已记录的请求特征，不重发对话。") : t("按当前状态预览，条件和会话保持由实际请求决定。")}
      </span>
    </div>
  );
}

type Props = EditorProps & { tab: string; groups: RoutingGroup[]; recent: RouteTrace[]; original?: RoutingGroup };
export function Advanced({ tab, group: g, options, update, groups, recent, original }: Props) {
  const [entry, setEntry] = useState<RouteEntry>(g.entries[0] ?? "cursor");

  const policy = g.policy ?? {};
  const set = (fields: typeof policy) => update({ ...g, policy: { ...policy, ...fields } });
  const modes = strategyOptions(),
    mode = modes.find((m) => m.value === g.strategy) ?? modes[0];
  const labels = entryLabels();
  const linked = groups.filter(
    (other) => other.enabled && other.id !== g.id && other.entries.some((e) => g.entries.includes(e)),
  );
  const selected = options.filter((o) => g.members.some((m) => m.model_id === o.value && m.enabled));
  const candidates = options.filter(
    (o) => matchesPattern(o.model, policy.pattern ?? "") && !g.members.some((m) => m.model_id === o.value),
  );
  const link = (id: string) => {
    const source = linked.find((x) => x.id === id);
    if (!source) return;
    const keep = g.members.filter((m) => m.options?.source_group !== id);
    const add = source.members.filter(
      (m) =>
        m.enabled &&
        (source.strategy !== "manual" || source.manual_target === m.model_id) &&
        !keep.some((v) => v.model_id === m.model_id),
    );
    update(
      withMembers(g, [
        ...keep,
        ...add.map((m) => ({
          ...m,
          destination: "",
          options: { ...m.options, source_group: id, source_revision: source.revision },
        })),
      ]),
    );
  };
  return (
    <div className={s.stack}>
      {tab === "members" && (
        <>
          <div className={s.line}>
            <strong>{t("客户端可见范围")}</strong>
            {Object.entries(labels)
              .filter(([key]) => key !== "external_api")
              .map(([key, label]) => {
                const e = key as RouteEntry;
                return (
                  <Checkbox
                    key={e}
                    label={label}
                    checked={g.entries.includes(e)}
                    onChange={(on) =>
                      update({ ...g, entries: on ? [...g.entries, e] : g.entries.filter((x) => x !== e) })
                    }
                  />
                );
              })}
          </div>
          <Checkbox
            label={t("在客户端模型列表中隐藏组内模型")}
            checked={!!policy.hide_members}
            onChange={(hide_members) => set({ hide_members })}
          />
          <GatewayField group={g} update={update} />
          <span className={s.note}>
            {t("路由方式")} · {mode.label}
          </span>
        </>
      )}
      {tab === "rules" && (
        <>
          <FormField label={t("路由方式")} hint={mode.hint}>
            <Select
              ariaLabel={t("路由方式")}
              value={mode.value}
              options={modes}
              onChange={(v) =>
                update({
                  ...g,
                  strategy: v as RouteStrategy,
                  manual_target: v === "manual" ? selected[0]?.value : null,
                })
              }
            />
          </FormField>
          {mode.value === "manual" && (
            <ModelSelect
              mode="single"
              label={t("手动选择模型")}
              options={selected}
              value={g.manual_target ?? ""}
              onChange={(manual_target) => update({ ...g, manual_target })}
            />
          )}
        </>
      )}
      {tab !== "advanced" && (
        <>
          <Plan
            group={g}
            entry={g.entries.includes(entry) ? entry : (g.entries[0] ?? "cursor")}
            setEntry={setEntry}
            recent={recent}
          />
        </>
      )}
      {tab === "advanced" && (
        <>
          <PolicyFields group={g} update={update} options={options} />
          {g.entries.some((e) => e !== "cursor") && (
            <span className={s.note}>{t("没有稳定会话标识的客户端只保留本轮工具关联。")}</span>
          )}
          <details className={s.advanced}>
            <summary>
              {t("发现与标识")} · group/{g.slug}
            </summary>
            <div className={s.stack}>
              <FormField
                label={t("调用 ID")}
                hint={
                  original && original.slug !== g.slug
                    ? t("更改后，使用旧 ID 的客户端需要重新选择此组。") +
                      " " +
                      original.entries
                        .filter((e) => e !== "cursor")
                        .map((e) => labels[e])
                        .join(" / ")
                    : "group/" + g.slug
                }
              >
                <TextInput
                  value={g.slug}
                  maxLength={64}
                  onChange={(e) => update({ ...g, slug: e.target.value.toLowerCase().replace(/[^a-z0-9-]/g, "") })}
                />
              </FormField>
              <FormField label={t("按模型名称匹配")} hint={t("用 * 匹配任意字符。新匹配项需确认后加入。")}>
                <TextInput
                  placeholder="gpt-*"
                  value={policy.pattern ?? ""}
                  onChange={(e) => set({ pattern: e.target.value })}
                />
              </FormField>
              {policy.pattern && (
                <Button
                  disabled={!candidates.length}
                  size="small"
                  onClick={() =>
                    update({
                      ...g,
                      members: selectMembers(g, [
                        ...g.members.map((m) => m.model_id),
                        ...candidates.map((o) => o.value),
                      ]),
                    })
                  }
                >
                  {t("加入 {n} 个匹配模型", { n: candidates.length })}
                </Button>
              )}
              {linked.length > 0 && (
                <FormField
                  label={t("关联路由组")}
                  hint={t("引入已授权成员。来源组变更后需重新关联，由当前组统一选路。")}
                >
                  <Select
                    ariaLabel={t("关联路由组")}
                    options={linked.map((v) => ({ value: v.id!, label: v.name }))}
                    value=""
                    triggerLabel={t("选择来源组")}
                    onChange={link}
                  />
                </FormField>
              )}
            </div>
          </details>
        </>
      )}
    </div>
  );
}
