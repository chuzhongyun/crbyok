import { useState } from "react";
import type { RouteHealth, RouteStrategy, RoutingGroup } from "../../api/generated";
import { copyTextToClipboard } from "../../api/client";
import { Button } from "../../ui/Button";
import { Switch } from "../../ui/Switch";
import { Select } from "../../ui/Select";
import { Card } from "../../ui/Card";
import { ActionMenu } from "../../ui/ActionMenu";
import { useMessage } from "../../ui/message";
import { reasonLabel, strategyOptions } from "./routing";
import { titleOf, type ModelChoice } from "./catalog";
import s from "./RoutingGroupsPage.module.scss";

export type Operation =
  | "edit"
  | "duplicate"
  | "test"
  | "reset"
  | "delete"
  | "history"
  | "recent"
  | "share"
  | "smart";
type Props = {
  group: RoutingGroup;
  options: ModelChoice[];
  health?: RouteHealth;
  busy: boolean;
  act: (op: Operation) => void;
  save: (g: RoutingGroup) => void;
  move: (from: string, direction: number) => void;
  drop: (from: string) => void;
};
export function GroupCard({ group: g, options, health, busy, act, save, move, drop }: Props) {
  const message = useMessage();
  const [picking, setPicking] = useState(false);
  const last = health?.recent
    .find((t) => !t.test && t.status === "completed")
    ?.steps.find((st) => st.reason === "completed");
  const manual = g.strategy === "manual" || picking;
  const next = health?.rows.find((r) => r.rank === 1);
  const active = g.members.filter((m) => m.enabled);
  const change = (strategy: RouteStrategy) => {
    if (strategy === "manual") {
      setPicking(true);
      return;
    }
    setPicking(false);
    save({ ...g, strategy, manual_target: null });
  };
  const ready = health?.rows.filter((r) => r.accounts_total != null && r.reason === "ready") ?? [];
  const failed = health?.rows.filter((r) => !["ready", "disabled", "manual", "rule"].includes(r.reason)) ?? [];
  const item = (id: Operation, label: string, disabled = false) => ({
    id,
    label,
    onSelect: () => act(id),
    disabled,
  });
  return (
    <Card
      className={s.card}
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        drop(e.dataTransfer.getData("text/x-routing-group"));
      }}
    >
      <div className={s.line}>
        <button
          className={s.handle}
          type="button"
          draggable={!busy}
          title={t("拖动排序，或按 Alt 和方向键移动")}
          onDragStart={(e) => e.dataTransfer.setData("text/x-routing-group", g.id!)}
          onKeyDown={(e) => {
            if (e.altKey && ["ArrowUp", "ArrowDown"].includes(e.key)) {
              e.preventDefault();
              move(g.id!, e.key === "ArrowUp" ? -1 : 1);
            }
          }}
        >
          ⠿
        </button>
        <div className={s.summary}>
          <div className={s.line}>
            <button className={s.plain} type="button" onClick={() => act("edit")}>
              {g.name}
            </button>
            {g.policy?.pinned && <span className={s.badge}>{t("已置顶")}</span>}
            <button
              className={s.copy}
              type="button"
              title={t("复制调用 ID")}
              onClick={() =>
                void copyTextToClipboard("group/" + g.slug)
                  .then(() => message(t("已复制")))
                  .catch((e) => message(String(e)))
              }
            >
              group/{g.slug} ⧉
            </button>
          </div>
          {g.policy?.note && <span>{g.policy.note}</span>}
        </div>
        <Select
          variant="toolbar"
          ariaLabel={t("路由方式")}
          disabled={busy}
          options={strategyOptions()}
          value={picking ? "manual" : (g.strategy ?? "ordered")}
          onChange={(v) => change(v as RouteStrategy)}
        />
        <Button variant="link" size="small" disabled={busy} onClick={() => act("edit")}>
          {t("编辑")}
        </Button>
        <ActionMenu
          disabled={busy}
          label={t("更多")}
          items={[
            item("recent", t("最近决策")),
            item("history", t("历史版本")),
            item("test", t("测试整组"), !g.enabled),
            {
              id: "pin",
              label: g.policy?.pinned ? t("取消置顶") : t("置顶"),
              onSelect: () => save({ ...g, policy: { ...g.policy, pinned: !g.policy?.pinned } }),
            },
            item("duplicate", t("复制为新组")),
            item("smart", t("智能编辑")),
            item("share", t("分享配置")),
            item("reset", t("重置会话偏好")),
            item("delete", t("删除")),
          ]}
        />
        <Switch
          label={t("启用路由组")}
          checked={g.enabled}
          disabled={busy}
          onChange={(enabled) => save({ ...g, enabled })}
        />
      </div>
      <div className={s.chips}>
        {picking && <span>{t("选择要固定使用的模型")}</span>}
        {g.members.map((m) => {
          const label = titleOf(options, m.model_id);
          const row = health?.rows.find((r) => r.model_id === m.model_id);
          const unavailable =
            !options.some((o) => o.value === m.model_id) ||
            (row && ["unavailable", "destination", "no_account", "linked"].includes(row.reason));
          const title = label + (row ? " · " + reasonLabel(row.reason) : "");
          return manual ? (
            <button
              type="button"
              className={s.chip}
              key={m.model_id}
              aria-pressed={m.model_id === g.manual_target}
              title={title}
              disabled={busy || !m.enabled || !!unavailable}
              onClick={() => {
                setPicking(false);
                save({ ...g, strategy: "manual", manual_target: m.model_id });
              }}
            >
              {m.model_id === g.manual_target ? "● " : "○ "}
              {label}
            </button>
          ) : (
            <span className={s.chip} key={m.model_id} title={title} data-off={!m.enabled || !!unavailable}>
              {label}
              {unavailable ? " · " + t("不可用") : ""}
            </span>
          );
        })}
        {picking && (
          <Button size="small" variant="link" onClick={() => setPicking(false)}>
            {t("取消")}
          </Button>
        )}
      </div>
      <div className={s.status}>
        {!g.enabled ? (
          <span>{t("已关闭")}</span>
        ) : (
          <>
            {last && (
              <span>
                {t("上次成功")} · {last.label}
              </span>
            )}
            {!manual && next && (
              <span>
                {t("预计下一次")} · {titleOf(options, next.model_id)}
              </span>
            )}
            {!next && !last && !failed.length && (
              <span>{t("已启用 {count} 个模型", { count: active.length })}</span>
            )}
            {ready.map((r) => (
              <span key={r.model_id} title={r.label}>
                {t("可用账号 {ready}/{total}", { ready: r.accounts_ready ?? 0, total: r.accounts_total ?? 0 })}
              </span>
            ))}
            {failed.map((r) => (
              <span key={r.model_id} className={s.warning}>
                {r.label} · {reasonLabel(r.reason)} {r.cooldown_seconds ? r.cooldown_seconds + " s" : ""}
              </span>
            ))}
          </>
        )}
        {!!g.policy?.rules?.length && <span>{t("{n} 条规则", { n: g.policy.rules.length })}</span>}
      </div>
    </Card>
  );
}
