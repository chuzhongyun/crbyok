import { useState } from "react";
import type { RouteEntry, RouteRule } from "../../api/generated";
import { Button } from "../../ui/Button";
import { TextInput } from "../../ui/FormControls";
import { ModelSelect } from "../../ui/ModelSelect";
import { Select } from "../../ui/Select";
import { entryLabels } from "./routing";
import type { EditorProps } from "./catalog";
import s from "./RoutingGroupsPage.module.scss";

export const efforts = ["low", "medium", "high", "xhigh", "max"].map((value) => ({ value, label: value }));
export function Rules({ group: g, options, update }: EditorProps) {
  const [drag, setDrag] = useState<number | null>(null);
  const rules = g.policy?.rules ?? [];
  const store = (rules: RouteRule[]) => update({ ...g, policy: { ...g.policy, rules } });
  const change = (i: number, fields: Partial<RouteRule>) =>
    store(rules.map((r, n) => (i === n ? { ...r, ...fields } : r)));
  const choices = options.filter((o) => g.members.some((m) => m.model_id === o.value));
  const labels = entryLabels();
  const kinds = [
    { value: "input", label: t("对话长度") },
    { value: "images", label: t("包含图片") },
    { value: "effort", label: t("推理等级") },
    { value: "entry", label: t("客户端") },
  ];
  const move = (i: number, j: number) => {
    if (j < 0 || j >= rules.length || i === j) return;
    const list = [...rules];
    list.splice(j, 0, ...list.splice(i, 1));
    store(list);
  };
  if (
    g.strategy === "manual" &&
    !rules.some((r) => !r.targets?.length || !(r.images || r.min_input || r.max_input || r.entry || r.effort))
  )
    return <span className={s.note}>{t("手动选择模型时，规则暂停生效。")}</span>;
  return (
    <div className={s.stack}>
      {rules.map((r, i) => {
        const hasLength = (r.min_input != null && r.min_input > 0) || (r.max_input ?? 0) > 0;
        const remaining = kinds.filter((k) =>
          k.value === "input"
            ? !hasLength
            : k.value === "images"
              ? !r.images
              : k.value === "effort"
                ? !r.effort
                : !r.entry,
        );
        const set = (f: Partial<RouteRule>) => change(i, f);
        return (
          <div
            key={i}
            className={s.block}
            draggable
            onDragStart={() => setDrag(i)}
            onDragEnd={() => setDrag(null)}
            onDragOver={(e) => e.preventDefault()}
            onDrop={(e) => {
              e.preventDefault();
              if (drag !== null) move(drag, i);
            }}
          >
            <div className={s.line}>
              <button
                type="button"
                className={s.handle}
                title={t("拖动排序，或按 Alt 和方向键移动")}
                onKeyDown={(e) => {
                  if (e.altKey && ["ArrowUp", "ArrowDown"].includes(e.key)) {
                    e.preventDefault();
                    move(i, i + (e.key === "ArrowUp" ? -1 : 1));
                  }
                }}
              >
                ⠿ {i + 1}
              </button>
              {hasLength && (
                <div className={s.line}>
                  <span>{t("对话长度")}</span>
                  <Select
                    ariaLabel={t("比较方式")}
                    value={r.min_input ? "min" : "max"}
                    options={[
                      { value: "min", label: "≥" },
                      { value: "max", label: "≤" },
                    ]}
                    onChange={(v) =>
                      set({ min_input: v === "min" ? r.max_input : 0, max_input: v === "max" ? r.min_input : 0 })
                    }
                  />
                  <div className={s.number}>
                    <TextInput
                      type="number"
                      min={1}
                      aria-label={t("对话长度")}
                      value={r.min_input || r.max_input}
                      onChange={(e) =>
                        set({
                          [r.min_input ? "min_input" : "max_input"]: Math.max(1, Math.floor(+e.target.value)),
                        })
                      }
                    />
                  </div>
                  <span>Token</span>
                  <Button
                    variant="ghost"
                    size="small"
                    aria-label={t("移除长度条件")}
                    onClick={() => set({ max_input: 0, min_input: 0 })}
                  >
                    ×
                  </Button>
                </div>
              )}
              {r.images && (
                <Button size="small" onClick={() => set({ images: false })}>
                  {t("包含图片")} ×
                </Button>
              )}
              {r.effort && (
                <Select
                  ariaLabel={t("推理等级")}
                  value={r.effort}
                  onChange={(effort) => set({ effort })}
                  options={[...efforts, { value: "", label: t("移除条件") }]}
                />
              )}
              {r.entry && (
                <Select
                  ariaLabel={t("客户端")}
                  value={r.entry}
                  onChange={(v) => set({ entry: (v as RouteEntry) || null })}
                  options={[
                    ...Object.entries(labels).map(([value, label]) => ({ value, label })),
                    { value: "", label: t("移除条件") },
                  ]}
                />
              )}
              {remaining.length > 0 && (
                <Select
                  variant="toolbar"
                  ariaLabel={t("添加条件")}
                  triggerLabel={t("添加条件")}
                  value=""
                  options={remaining}
                  onChange={(v) =>
                    set(
                      v === "images"
                        ? { images: true }
                        : v === "effort"
                          ? { effort: "high" }
                          : v === "entry"
                            ? { entry: g.entries[0] ?? "cursor" }
                            : { min_input: 32000 },
                    )
                  }
                />
              )}
              <span className={s.grow} />
              <Button size="small" variant="ghost" onClick={() => store(rules.filter((_, n) => i !== n))}>
                {t("删除规则")}
              </Button>
            </div>
            <div className={s.line}>
              <Select
                ariaLabel={t("匹配后")}
                value={r.exclusive ? "only" : "first"}
                options={[
                  { value: "first", label: t("优先使用") },
                  { value: "only", label: t("仅使用") },
                ]}
                onChange={(v) => set({ exclusive: v === "only" })}
              />
              <ModelSelect
                mode="multiple"
                searchable
                options={choices}
                value={r.targets ?? []}
                label={t("目标模型")}
                emptyLabel={t("选择模型")}
                onChange={(targets) => set({ targets })}
              />
            </div>
            {r.targets?.map((id, j) => (
              <span key={id} className={s.note}>
                {j + 1} · {choices.find((o) => o.value === id)?.label ?? id} ·{" "}
                {choices.find((o) => o.value === id)?.group}
              </span>
            ))}
          </div>
        );
      })}
      <div className={s.line}>
        <Button size="small" disabled={g.members.length < 2} onClick={() => store([...rules, { targets: [] }])}>
          ＋ {t("添加规则")}
        </Button>
        {!rules.length && g.members.length > 1 && (
          <Button
            variant="link"
            size="small"
            onClick={() => store([{ images: true, targets: [g.members[1].model_id] }])}
          >
            {t("添加示例规则")}
          </Button>
        )}
        <span className={s.note}>
          {g.members.length < 2
            ? t("添加两个模型后即可设置规则。")
            : rules.length
              ? t("从上到下匹配第一条规则，同一行的条件需同时满足。")
              : t("没有规则时按组的路由方式选择。")}
        </span>
      </div>
    </div>
  );
}
