import { RouteLog } from "./RouteLog";
import { useState } from "react";
import type { RouteHealth, RoutingGroup } from "../../api/generated";
import { Button } from "../../ui/Button";
import { Modal } from "../../ui/Modal";
import { entryLabels, reasonLabel, routeResult, strategyOptions, summarize } from "./routing";
import { accountLabel, titleOf, type ModelChoice } from "./catalog";
import { affinities } from "./PolicyFields";
import s from "./RoutingGroupsPage.module.scss";
type Props = {
  group: RoutingGroup;
  health?: RouteHealth;
  options: ModelChoice[];
  history: boolean;
  close: () => void;
  restore: (g: RoutingGroup) => void;
};
export function Inspector({ group, health, options, history, close, restore }: Props) {
  const [focus, setFocus] = useState("");
  const traces = health?.recent ?? [];
  const summary = summarize(traces);
  const labels = entryLabels();
  const selected = traces.find((t) => t.request_id === focus);
  const versions = health?.versions ?? [];
  const describe = (g: RoutingGroup) => (
    <div className={s.stack}>
      <strong>
        {g.name} · group/{g.slug}
      </strong>
      <span>
        {strategyOptions().find((x) => x.value === g.strategy)?.label} ·{" "}
        {affinities().find((a) => a.value === (g.policy?.affinity ?? "auto"))?.label} ·{" "}
        {t("{n} 条规则", { n: g.policy?.rules?.length ?? 0 })} · {g.entries.map((e) => labels[e]).join(" / ")}
      </span>
      {g.members.map((m) => (
        <span key={m.model_id}>
          {m.enabled ? "●" : "○"} {titleOf(options, m.model_id)} {g.strategy === "weighted" ? "×" + m.weight : ""}
          {m.options?.effort && " · " + m.options.effort}
          {m.options?.accounts?.length ? " · " + accountLabel(options, g, m.model_id) : ""}
          {g.strategy === "manual" && g.manual_target === m.model_id ? " · " + t("手动") : ""}
        </span>
      ))}
      {g.policy?.rules?.map((rule, i) => (
        <span className={s.note} key={i}>
          {i + 1} ·{" "}
          {[
            rule.entry && labels[rule.entry],
            rule.images && t("包含图片"),
            rule.effort,
            rule.min_input ? t("对话长度") + " ≥ " + rule.min_input : "",
            rule.max_input ? t("对话长度") + " ≤ " + rule.max_input : "",
          ]
            .filter(Boolean)
            .join(" + ")}{" "}
          · {rule.exclusive ? t("仅使用") : t("优先使用")}{" "}
          {rule.targets?.map((id) => titleOf(options, id)).join(" → ")}
        </span>
      ))}
      {g.policy?.note && <span className={s.note}>{g.policy.note}</span>}
    </div>
  );
  return (
    <Modal
      open
      wide
      title={history ? t("历史版本") : selected ? t("实时路由") : t("最近决策")}
      closeLabel={t("关闭")}
      onClose={close}
    >
      <div className={s.stack}>
        {history ? (
          <>
            <div className={s.block}>
              {t("当前版本")}
              {describe(group)}
            </div>
            {!versions.length && <span>{t("还没有历史版本")}</span>}
            {versions.map((v, i) => (
              <div className={s.block} key={v.revision}>
                <span className={s.note}>{t("之前的版本 {n}", { n: i + 1 })}</span>
                {describe(v)}
                <Button
                  onClick={() =>
                    restore({
                      ...v,
                      id: group.id,
                      revision: group.revision,
                      members: v.members.map((m) => ({ ...m, destination: "" })),
                    })
                  }
                >
                  {t("恢复到编辑器")}
                </Button>
              </div>
            ))}
          </>
        ) : selected ? (
          <>
            <Button variant="link" onClick={() => setFocus("")}>
              {t("返回")}
            </Button>
            <strong>
              {selected.group_name} · {labels[selected.entry]}
            </strong>
            <RouteLog trace={selected} />
          </>
        ) : (
          <>
            <strong>{group.name}</strong>
            <div className={s.status}>
              <span>
                {t("成功")} {summary.success}/{summary.count}
              </span>
              <span>
                {t("换模型")} {summary.switches}
              </span>
              <span>
                {t("换账号")} {summary.accounts}
              </span>
            </div>
            {!traces.length && <span>{t("暂无调用记录")}</span>}
            {traces.map((trace) => (
              <div className={s.block} key={trace.request_id}>
                <div className={s.line}>
                  <strong>
                    {labels[trace.entry]} · {reasonLabel(trace.status)}
                  </strong>
                  <span className={s.note}>
                    {new Date(trace.started_at_ms).toLocaleString()} · {trace.duration_ms} ms
                  </span>
                  <Button variant="link" onClick={() => setFocus(trace.request_id)}>
                    {t("查看路由")}
                  </Button>
                </div>
                <span>{routeResult(trace)}</span>
              </div>
            ))}
          </>
        )}
      </div>
    </Modal>
  );
}
