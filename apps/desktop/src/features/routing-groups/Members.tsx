import { useState } from "react";
import { Link, useLocation } from "react-router-dom";
import { pluginPage } from "../../routes/destinations";
import type { RoutingMember, RoutingRow, RouteMemberOptions } from "../../api/generated";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { TextInput } from "../../ui/FormControls";
import { ModelSelect } from "../../ui/ModelSelect";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import { reasonLabel, reorder, selectMembers, withMembers } from "./routing";
import type { EditorProps } from "./catalog";
import { efforts } from "./Rules";
import s from "./RoutingGroupsPage.module.scss";

type Props = EditorProps & { rows: RoutingRow[]; test?: (id: string) => void };
export function Members({ group: g, options, update, rows, test }: Props) {
  const [drag, setDrag] = useState<number | null>(null);
  const [confirm, setConfirm] = useState<RoutingMember[] | null>(null);
  const [detail, setDetail] = useState("");
  const [pool, setPool] = useState("");
  const members = g.members;
  const commit = (list: RoutingMember[]) => update(withMembers(g, list));
  const replace = (list: RoutingMember[]) => {
    if (g.policy?.rules?.some((r) => r.targets?.some((id) => !list.some((m) => m.model_id === id))))
      setConfirm(list);
    else commit(list);
  };
  const member = (id: string, change: Partial<RoutingMember>) =>
    update({ ...g, members: members.map((m) => (m.model_id === id ? { ...m, ...change } : m)) });
  const patch = (m: RoutingMember, o: RouteMemberOptions) =>
    member(m.model_id, { options: { ...m.options, ...o } });
  const location = useLocation();
  const total = members.filter((m) => m.enabled).reduce((v, m) => v + (m.weight ?? 1), 0);
  const selected = members.map((m) => options.find((o) => o.value === m.model_id));
  const showCost = ["cheap", "free", "expiring", "free_cheap"].includes(g.strategy ?? "");
  return (
    <>
      <div className={s.field}>
        <span>{t("模型")}</span>
        <div className={s.stack}>
          {members.map((m, i) => {
            const id = m.model_id;
            const choice = selected[i],
              row = rows.find((r) => r.model_id === id);
            const missing = !choice || row?.reason === "unavailable";
            const moved = !!m.destination && !!row?.destination && m.destination !== row.destination;
            const price = m.options?.price_micros;
            return (
              <div
                key={id}
                className={s.member}
                onDragOver={(e) => e.preventDefault()}
                onDrop={(e) => {
                  e.preventDefault();
                  if (drag != null) update({ ...g, members: reorder(members, drag, i) });
                  setDrag(null);
                }}
              >
                <div className={s.line}>
                  <button
                    className={s.handle}
                    type="button"
                    draggable
                    title={t("拖动排序，或按 Alt 和方向键移动")}
                    onDragStart={(e) => {
                      e.dataTransfer.setData("text/plain", id);
                      setDrag(i);
                    }}
                    onDragEnd={() => setDrag(null)}
                    onKeyDown={(e) => {
                      if (e.altKey && ["ArrowUp", "ArrowDown"].includes(e.key)) {
                        e.preventDefault();
                        update({ ...g, members: reorder(members, i, i + (e.key === "ArrowUp" ? -1 : 1)) });
                      }
                    }}
                  >
                    ⠿ {i + 1}
                  </button>
                  <div className={s.summary}>
                    <button type="button" className={s.plain} onClick={() => setDetail(detail === id ? "" : id)}>
                      {choice?.label || row?.label || id}
                    </button>
                    <span>
                      {choice?.accountPlugin ? (
                        <Link
                          to={pluginPage(choice.accountPlugin)}
                          state={{ from: location.pathname + location.search }}
                        >
                          {choice.group} · {t("插件账号")} ›
                        </Link>
                      ) : (
                        choice?.group
                      )}
                      {m.options?.source_group ? " · " + t("关联组") : ""} {m.options?.effort || ""}
                    </span>
                  </div>
                  {g.strategy === "weighted" && (
                    <div className={s.line}>
                      <div className={s.number}>
                        <TextInput
                          type="number"
                          aria-label={t("权重")}
                          min={1}
                          max={100}
                          value={m.weight ?? 1}
                          onChange={(e) =>
                            member(id, { weight: Math.max(1, Math.min(100, Math.floor(+e.target.value))) })
                          }
                        />
                      </div>
                      <span className={s.note}>
                        {m.enabled ? Math.round((100 * (m.weight ?? 1)) / (total || 1)) : 0}%
                      </span>
                    </div>
                  )}
                  {missing ? (
                    <Link to={id.startsWith("plugin:") ? "/plugins" : "/providers"}>{t("不可用")}</Link>
                  ) : moved ? (
                    <span className={s.warning}>{t("需重新授权")}</span>
                  ) : (
                    row &&
                    !["manual", "rule"].includes(row.reason) && (
                      <span className={s.note}>{reasonLabel(row.reason)}</span>
                    )
                  )}
                  <Button
                    size="small"
                    variant="link"
                    disabled={!test || missing || !m.enabled}
                    title={test ? t("测试此模型") : t("保存并启用后可测试")}
                    onClick={() => test?.(id)}
                  >
                    {t("测试")}
                  </Button>
                  <Switch
                    label={t("启用模型")}
                    checked={m.enabled}
                    onChange={(enabled) => member(id, { enabled })}
                  />
                  <Button
                    size="small"
                    variant="ghost"
                    aria-label={t("移除")}
                    onClick={() => replace(members.filter((x) => x !== m))}
                  >
                    ×
                  </Button>
                </div>
                {(detail === id || showCost) && (
                  <div className={s.line}>
                    {detail === id && (
                      <>
                        <span className={s.note}>{row?.host ?? choice?.group}</span>
                        <Select
                          ariaLabel={t("固定推理等级")}
                          value={m.options?.effort ?? ""}
                          options={[{ value: "", label: t("跟随请求") }, ...efforts]}
                          onChange={(effort) => patch(m, { effort })}
                        />
                      </>
                    )}
                    {detail === id && !m.options?.effort && (
                      <details>
                        <summary>{t("推理等级映射")}</summary>
                        <div className={s.fields}>
                          {efforts.map(({ value }) => (
                            <label className={s.line} key={value}>
                              {value} →
                              <Select
                                ariaLabel={value}
                                value={m.options?.effort_map?.[value] ?? ""}
                                options={[{ value: "", label: t("跟随请求") }, ...efforts]}
                                onChange={(next) => {
                                  const map = { ...m.options?.effort_map };
                                  if (next) map[value] = next;
                                  else delete map[value];
                                  patch(m, { effort_map: map });
                                }}
                              />
                            </label>
                          ))}
                        </div>
                      </details>
                    )}
                    {showCost && (
                      <>
                        <span className={s.note}>{t("参考单价（每百万 Token，免费填 0）")}</span>
                        <div className={s.number}>
                          <TextInput
                            aria-label={t("参考单价")}
                            type="number"
                            min={0}
                            step="any"
                            value={price == null ? "" : price / 1e6}
                            onChange={(e) =>
                              patch(m, {
                                price_micros:
                                  e.target.value === ""
                                    ? null
                                    : Math.min(1e15, Math.max(0, Math.round(+e.target.value * 1e6))),
                              })
                            }
                          />
                        </div>
                      </>
                    )}
                  </div>
                )}
              </div>
            );
          })}
          <div className={s.line}>
            {options.length ? (
              <ModelSelect
                searchable
                mode="multiple"
                options={options}
                value={members.map((m) => m.model_id)}
                label={members.length ? t("再加一个模型") : t("添加模型")}
                emptyLabel={t("选择模型")}
                onChange={(ids) => replace(selectMembers(g, ids))}
              />
            ) : (
              <Link to="/providers">{t("去添加模型")}</Link>
            )}
            {g.strategy === "weighted" && members.length > 1 && (
              <Button
                variant="link"
                size="small"
                onClick={() =>
                  update({ ...g, members: [...members].sort((a, b) => (b.weight ?? 1) - (a.weight ?? 1)) })
                }
              >
                {t("按权重排序")}
              </Button>
            )}
          </div>
        </div>
      </div>
      {selected.map((opt, i) => {
        const m = members[i],
          chosen = m.options?.accounts ?? [];
        if (!opt || (!chosen.length && opt.accounts.length < 2)) return null;
        const change = (accounts: string[]) => patch(m, { accounts });
        const missing = chosen.filter((id) => !opt.accounts.some((a) => a.id === id));
        return (
          <div className={s.field} key={m.model_id}>
            <span>{t("账号")}</span>
            <div className={s.stack}>
              <div className={s.line}>
                <span>
                  {opt.group} · {opt.label}
                </span>
                <Button size="small" onClick={() => setPool(pool === m.model_id ? "" : m.model_id)}>
                  {chosen.length ? t("已选 {count} 个账号", { count: chosen.length }) : t("全部可用账号")} ▾
                </Button>
              </div>
              {missing.length > 0 && <span className={s.warning}>{t("所选账号已失效，请重新选择。")}</span>}
              {pool === m.model_id && (
                <div className={s.stack}>
                  <Checkbox
                    label={t("全部可用账号")}
                    checked={!chosen.length}
                    onChange={(on) => change(on ? [] : opt.accounts.map((a) => a.id))}
                  />
                  {opt.accounts.map((a, j) => (
                    <Checkbox
                      key={a.id}
                      label={
                        (a.displayName || t("账号 {n}", { n: j + 1 })) +
                        (a.state.status === "ready" ? "" : " · " + t("不可用"))
                      }
                      checked={!chosen.length || chosen.includes(a.id)}
                      disabled={chosen.length === 1 && chosen[0] === a.id}
                      onChange={(on) =>
                        change(
                          on
                            ? [...chosen, a.id]
                            : (chosen.length ? chosen : opt.accounts.map((v) => v.id)).filter((id) => id !== a.id),
                        )
                      }
                    />
                  ))}
                  {missing.length > 0 && (
                    <Button
                      size="small"
                      onClick={() => change(opt.accounts.map((a) => a.id))}
                      disabled={!opt.accounts.length}
                    >
                      {t("选择当前账号")}
                    </Button>
                  )}
                </div>
              )}
            </div>
          </div>
        );
      })}
      {confirm && (
        <ConfirmDialog
          open
          title={t("移除规则中的模型？")}
          onCancel={() => setConfirm(null)}
          onConfirm={() => {
            commit(confirm);
            setConfirm(null);
          }}
        >
          {t("将移除相关目标，没有目标的规则会一并删除。")}
        </ConfirmDialog>
      )}
    </>
  );
}
