import { useState, type ReactNode } from "react";
import type { RouteAffinity, RoutePolicy } from "../../api/generated";
import { TextInput } from "../../ui/FormControls";
import { ModelSelect } from "../../ui/ModelSelect";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import type { EditorProps } from "./catalog";
import s from "./RoutingGroupsPage.module.scss";

export function affinities() {
  return [
    { value: "auto", label: t("自动"), hint: t("最近五分钟内优先沿用原模型和账号。") },
    { value: "session", label: t("整段会话"), hint: t("原模型不可用时允许重新选择。") },
    { value: "turn", label: t("仅本轮"), hint: t("新消息重新选路，工具回传留在原账号。") },
    { value: "off", label: t("关闭"), hint: t("不保留跨轮偏好，仍保护工具回传。") },
    { value: "strict", label: t("严格"), hint: t("原模型或账号不可用时直接报错。") },
  ];
}

function Row({
  label,
  hint,
  children,
  focus,
}: {
  focus?: string;
  label: string;
  hint?: string;
  children: ReactNode;
}) {
  return (
    <div data-focus={focus} className={s.field}>
      <span>{label}</span>
      <div className={s.summary}>
        <div className={s.line}>{children}</div>
        {hint && <span>{hint}</span>}
      </div>
    </div>
  );
}

function Segments({
  label,
  items,
  value,
  change,
}: {
  label: string;
  items: [string, string][];
  value: string;
  change: (v: string) => void;
}) {
  return (
    <SegmentedGroup ariaLabel={label} className={s.line}>
      {items.map(([id, text]) => (
        <button type="button" key={id} aria-pressed={value === id} onClick={() => change(id)}>
          {text}
        </button>
      ))}
    </SegmentedGroup>
  );
}

const levels = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
const defaults = levels.slice(2);
const seconds = [30, 60, 120];

export function PolicyFields({ group: g, options, update }: EditorProps) {
  const p = g.policy ?? {};
  const set = (patch: Partial<RoutePolicy>) => update({ ...g, policy: { ...p, ...patch } });
  const [customTime, setTime] = useState(!!p.first_token_ms && !seconds.includes(p.first_token_ms / 1000));
  const [customContext, setContext] = useState(!!p.context);
  const selected = options.filter((o) => g.members.some((m) => m.enabled && m.model_id === o.value));
  const windows = selected
    .filter((o) => g.strategy !== "manual" || o.value === g.manual_target)
    .map((o) => o.context ?? 128000);
  const budget = windows.length ? (p.largest_context ? Math.max(...windows) : Math.min(...windows)) : 0;
  const duration = (ms: number) => (ms % 60000 ? t("{n} 秒", { n: ms / 1000 }) : t("{n} 分钟", { n: ms / 60000 }));
  const waits = Array.from(new Set([60000, 120000, 240000, ...(p.wait_ms ? [p.wait_ms] : [])]));
  const stays = affinities();
  const stay = stays.find((a) => a.value === p.affinity) ?? stays[0];

  const chosen = p.effort_levels ?? [];
  const number = (
    label: string,
    field: "context" | "compact_at" | "output" | "concurrency" | "first_token_ms",
    max = 2147483647,
  ) => {
    const scale = field === "first_token_ms" ? 1000 : 1;
    return (
      <div className={s.numeric}>
        <TextInput
          aria-label={label}
          type="number"
          min={1}
          max={max}
          placeholder={t("默认")}
          value={p[field] ? p[field] / scale : ""}
          onChange={(e) => set({ [field]: Math.min(max, Math.max(0, Math.floor(+e.target.value))) * scale })}
        />
      </div>
    );
  };
  return (
    <>
      <details className={s.advanced}>
        <summary>
          {t("切换与等待")}{" "}
          <span className={s.note}>
            {[
              p.rate_limited_last,
              p.first_token_ms,
              p.wait_ms,
              p.concurrency,
              p.affinity && p.affinity !== "auto",
            ].filter(Boolean).length || t("默认")}
          </span>
        </summary>
        <div className={s.stack}>
          <Row
            focus="rate-limit"
            label={t("被限流时")}
            hint={
              p.rate_limited_last
                ? t("429 后将该模型或账号排到队尾，直到应用重启。仍遵守服务端冷却时间。")
                : t("冷却结束后按原策略选择。")
            }
          >
            <Segments
              label={t("被限流时")}
              items={[
                ["keep", t("保持原位")],
                ["last", t("排到最后")],
              ]}
              value={p.rate_limited_last ? "last" : "keep"}
              change={(v) => set({ rate_limited_last: v === "last" })}
            />
          </Row>
          <Row
            focus="first"
            label={t("迟迟不出字")}
            hint={t("流式请求在收到正文、思考或工具调用前可换成员。连续两次超时后暂停使用该模型或账号。")}
          >
            <Segments
              label={t("迟迟不出字")}
              items={[
                ["0", t("一直等")],
                ...seconds.map((n): [string, string] => [String(n), duration(n * 1000)]),
                ["custom", t("自定义")],
              ]}
              value={customTime ? "custom" : String((p.first_token_ms ?? 0) / 1000)}
              change={(v) => {
                setTime(v === "custom");
                set({ first_token_ms: v === "custom" ? p.first_token_ms || 30000 : +v * 1000 });
              }}
            />
            {customTime && (
              <>
                {number(t("等待秒数"), "first_token_ms", 600)}
                {t("秒")}
              </>
            )}
          </Row>
          <Row
            focus="wait"
            label={t("成员全都忙")}
            hint={t("仅在尚未输出时等待空闲账号，或退避重试临时错误。达到请求期限即停止。")}
          >
            <Segments
              label={t("成员全都忙")}
              items={[["0", t("关闭")], ...waits.map((ms): [string, string] => [String(ms), duration(ms)])]}
              value={String(p.wait_ms || 0)}
              change={(v) => set({ wait_ms: +v })}
            />
          </Row>
        </div>
      </details>
      <details className={s.advanced}>
        <summary>
          {t("上下文与输出")}{" "}
          <span className={s.note}>
            {[p.context, p.largest_context, p.compact_at, p.output].filter(Boolean).length || t("默认")}
          </span>
        </summary>
        <div className={s.stack}>
          <Row
            focus="context"
            label={t("上下文窗口")}
            hint={t("较小的模型容纳不下请求时会跳过。未声明窗口的成员在 Cursor 中按 128k 计算。")}
          >
            <Segments
              label={t("上下文窗口")}
              items={[
                ["max", t("最大模型的")],
                ["min", t("最小模型的")],
                ["custom", t("自定义")],
              ]}
              value={customContext ? "custom" : p.largest_context ? "max" : "min"}
              change={(v) => {
                setContext(v === "custom");
                set({
                  largest_context: v === "max",
                  context: v === "custom" ? p.context || budget || 128000 : 0,
                });
              }}
            />
            {customContext
              ? number(t("自定义窗口"), "context")
              : budget > 0 && <span className={s.note}>{budget.toLocaleString()} tokens</span>}
          </Row>
          <Row
            focus="compact"
            label={t("压缩阈值")}
            hint={t("Cursor 达到该输入量时提前压缩。默认保留窗口的 10% 作为余量。")}
          >
            {number(t("压缩阈值"), "compact_at")} tokens
          </Row>
          <Row focus="output" label={t("最大输出")} hint={t("同时受请求和成员自身的输出限制。")}>
            {number(t("最大输出"), "output")} tokens
          </Row>
          <Row label={t("并发请求数")}>{number(t("并发请求数"), "concurrency", 1000)}</Row>
          <Row focus="affinity" label={t("会话保持")} hint={stay.hint}>
            <Segments
              label={t("会话保持")}
              items={stays.map((v) => [v.value, v.label])}
              value={stay.value}
              change={(v) => set({ affinity: v as RouteAffinity })}
            />
          </Row>
        </div>
      </details>
      <details className={s.advanced}>
        <summary>
          {t("隐私与脱敏")}{" "}
          <span className={s.note}>{[p.review_sensitive, p.always_mask].filter(Boolean).length || t("默认")}</span>
        </summary>
        <div className={s.stack}>
          <Row focus="mask" label={t("审查")} hint={t("使用本机隐私规则，命中敏感内容时在发送前阻断。")}>
            <Segments
              label={t("审查")}
              items={[
                ["off", t("关闭")],
                ["block", t("命中即阻断")],
              ]}
              value={p.review_sensitive ? "block" : "off"}
              change={(v) => set({ review_sensitive: v === "block" })}
            />
          </Row>
          <Row label={t("脱敏")} hint={t("始终脱敏会对所有成员启用本机隐私规则，忽略供应商的免脱敏设置。")}>
            <Segments
              label={t("脱敏")}
              items={[
                ["follow", t("跟随供应商")],
                ["mask", t("始终脱敏")],
              ]}
              value={p.always_mask ? "mask" : "follow"}
              change={(v) => set({ always_mask: v === "mask" })}
            />
          </Row>
        </div>
      </details>
      <details className={s.advanced}>
        <summary>
          {t("推理")}{" "}
          <span className={s.note}>
            {[p.classifier, p.effort_levels?.length].filter(Boolean).length || t("默认")}
          </span>
        </summary>
        <div className={s.stack}>
          <Row
            focus="effort"
            label={t("推理强度")}
            hint={
              p.classifier
                ? t("每轮会把最近一条用户消息的文本发给判断模型，可能额外计费。失败时沿用 Agent 的要求。")
                : t("沿用 Agent 请求的推理强度。")
            }
          >
            <Segments
              label={t("推理强度")}
              items={[
                ["agent", t("按 Agent")],
                ...(selected.length ? [["turn", t("每轮判断")] as [string, string]] : []),
              ]}
              value={p.classifier ? "turn" : "agent"}
              change={(v) => set({ classifier: v === "turn" ? selected[0].value : "" })}
            />
            {p.classifier && (
              <ModelSelect
                mode="single"
                label={t("判断模型")}
                options={selected}
                value={p.classifier}
                onChange={(classifier) => set({ classifier })}
              />
            )}
          </Row>
          <Row
            label={t("推理档位")}
            hint={
              chosen.length
                ? t("向客户端提供所选档位。成员不支持时使用最近的可用档位。")
                : t("只提供成员共同支持的档位。")
            }
          >
            <Segments
              label={t("推理档位")}
              items={[
                ["common", t("成员共有")],
                ["custom", t("自定义")],
              ]}
              value={chosen.length ? "custom" : "common"}
              change={(v) => set({ effort_levels: v === "custom" ? defaults : [] })}
            />
            {chosen.length > 0 && (
              <div className={s.line}>
                {levels.map((level) => (
                  <button
                    key={level}
                    className={s.chip}
                    type="button"
                    aria-pressed={chosen.includes(level)}
                    disabled={chosen.length === 1 && chosen.includes(level)}
                    onClick={() =>
                      set({ effort_levels: levels.filter((l) => chosen.includes(l) !== (l === level)) })
                    }
                  >
                    {level}
                  </button>
                ))}
              </div>
            )}
          </Row>
        </div>
      </details>
    </>
  );
}

export function GatewayField({ group: g, update }: Pick<EditorProps, "group" | "update">) {
  const gateway = g.entries.includes("external_api");
  return (
    <Row label={t("网关密钥")} hint={t("使用外部 API 设置中的全局密钥。关闭后该密钥无法列出或调用此组。")}>
      <Segments
        label={t("网关密钥")}
        items={[
          ["off", t("关闭")],
          ["on", t("允许外部 API")],
        ]}
        value={gateway ? "on" : "off"}
        change={(v) =>
          update({
            ...g,
            entries:
              v === "on"
                ? [...new Set([...g.entries, "external_api" as const])]
                : g.entries.filter((e) => e !== "external_api"),
          })
        }
      />
    </Row>
  );
}
