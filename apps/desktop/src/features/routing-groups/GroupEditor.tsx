import { usePageTab } from "../../routes/useDestination";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { useState } from "react";
import type { RouteHealth, RoutingGroup } from "../../api/generated";
import { Button } from "../../ui/Button";
import { Card } from "../../ui/Card";
import { TextInput } from "../../ui/FormControls";
import { Advanced } from "./Advanced";
import { Members } from "./Members";
import { Rules } from "./Rules";
import { slugFor, type UsedSlug } from "./routing";
import type { EditorProps } from "./catalog";
import s from "./RoutingGroupsPage.module.scss";

type Props = EditorProps & {
  original?: RoutingGroup;
  groups: RoutingGroup[];
  taken: UsedSlug[];
  busy: boolean;
  dirty: boolean;
  health?: RouteHealth;
  close: () => void;
  save: (g: RoutingGroup) => void;
  test: (id?: string) => void;
  inspect: (kind: "history" | "recent") => void;
  inspectDisabled: boolean;
  smart: () => void;
};
export function GroupEditor({
  group: g,
  original,
  groups,
  taken,
  update,
  options,
  busy,
  dirty,
  health,
  close,
  save,
  test,
  smart,
  inspect,
  inspectDisabled,
}: Props) {
  const [active, setTab] = usePageTab();
  const tab = ["rules", "advanced"].includes(active) ? active : "members";
  const [customId, setCustomId] = useState(!!original);
  const conflict = taken.some((v) => v.slug === g.slug && (!v.id || v.id !== g.id));
  const invalid = g.policy?.rules?.some(
    (r) => !r.targets?.length || !(r.images || r.min_input || r.max_input || r.entry || r.effort),
  );
  const error = conflict
    ? t("调用 ID 已被使用")
    : !g.slug
      ? t("请设置调用 ID")
      : invalid
        ? t("请为每条规则选择条件和模型")
        : g.enabled && !g.entries.length
          ? t("请选择客户端可见范围")
          : g.enabled && g.members.length && !g.members.some((m) => m.enabled)
            ? t("请至少启用一个模型")
            : g.strategy === "manual" && !g.members.some((m) => m.model_id === g.manual_target && m.enabled)
              ? t("请选择一个已启用的固定模型")
              : "";
  const mayTest = !!(original?.enabled && !dirty && !busy);
  return (
    <Card className={s.editor}>
      <div className={s.line}>
        <strong>{original?.name ?? t("新建组")}</strong>
        <span className={s.grow} />
        <Button size="small" variant="ghost" onClick={smart}>
          {t("智能编辑")}
        </Button>
        <Button variant="ghost" size="small" aria-label={t("收起")} onClick={close}>
          ×
        </Button>
      </div>
      <div className={s.line}>
        <SegmentedGroup ariaLabel={t("路由组")}>
          {[
            ["members", t("成员与范围")],
            ["rules", t("规则与策略")],
            ["advanced", t("高级")],
          ].map(([value, label]) => (
            <button type="button" key={value} aria-pressed={tab === value} onClick={() => setTab(value)}>
              {label}
            </button>
          ))}
        </SegmentedGroup>
        {original && (
          <>
            <Button variant="link" disabled={inspectDisabled} size="small" onClick={() => inspect("recent")}>
              {t("最近决策")}
            </Button>
            <Button variant="link" disabled={inspectDisabled} size="small" onClick={() => inspect("history")}>
              {t("历史版本")}
            </Button>
          </>
        )}
      </div>
      {!original && <small className={s.note}>{t("保存后可测试，并查看最近决策和历史版本。")}</small>}
      {tab === "members" && (
        <>
          <div className={s.field}>
            <span>{t("名称")}</span>
            <div className={s.stack}>
              <TextInput
                autoFocus={!original}
                aria-label={t("名称")}
                value={g.name}
                placeholder={t("例如，日常编程")}
                maxLength={80}
                onChange={(e) => {
                  const name = e.target.value;
                  update({ ...g, name, slug: customId ? g.slug : slugFor(name, taken) });
                }}
              />
              <span className={s.note}>
                {t("客户端中显示为 {name}", { name: g.name.trim() || t("新建组") })} · <code>group/{g.slug}</code>
              </span>
            </div>
          </div>
          <div className={s.field}>
            <span>{t("备注")}</span>
            <TextInput
              aria-label={t("备注")}
              maxLength={300}
              placeholder={t("可选")}
              value={g.policy?.note ?? ""}
              onChange={(e) => update({ ...g, policy: { ...g.policy, note: e.target.value } })}
            />
          </div>
          <Members
            group={g}
            options={options}
            rows={health?.rows ?? []}
            update={update}
            test={mayTest ? test : undefined}
          />
        </>
      )}
      {tab === "rules" && (
        <div className={s.field}>
          <span>{t("规则")}</span>
          <Rules group={g} options={options} update={update} />
        </div>
      )}
      <Advanced
        tab={tab}
        group={g}
        original={original}
        groups={groups}
        recent={health?.recent ?? []}
        options={options}
        update={(next) => {
          if (next.slug !== g.slug) setCustomId(true);
          update(next);
        }}
      />
      {error && (
        <span className={s.warning} role="alert">
          {error}
        </span>
      )}
      <div className={s.line}>
        {original && (
          <Button size="small" variant="link" disabled={!mayTest} onClick={() => test()}>
            {t("测试整组")}
          </Button>
        )}
        <span className={s.grow} />
        <Button disabled={busy} variant="ghost" onClick={close}>
          {t("取消")}
        </Button>
        <Button
          disabled={busy || !!error || !g.name.trim() || !g.members.length || (!dirty && !!original)}
          variant="primary"
          onClick={() => save(g)}
        >
          {t("保存")}
        </Button>
      </div>
    </Card>
  );
}
