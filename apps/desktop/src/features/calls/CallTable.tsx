import { groupCalls } from "./grouping";
import type { CallSummary } from "../../api/generated";
import { usePreferences } from "../../app/preferences";
import type { DataTableColumn } from "../../ui/DataTable";
import { Icon } from "../../ui/Icon";
import { VirtualList } from "../../ui/VirtualList";
import { agentCallFields, callKindLabel, callModelLabel, resolveCallClient } from "./callSource";
import styles from "./CallTable.module.scss";

const value = (input: string | number | null | undefined) => input ?? "-";
const milliseconds = (input: number | null | undefined) => (input == null ? "-" : `${input} ms`);

export function callRouteLabel(call: Pick<CallSummary, "route" | "provider_type">): string {
  if (call.route === "cursor_official") return t("Cursor 官方");
  if (call.route === "plugin" || call.provider_type === "plugin") return t("插件");
  return "BYOK";
}

export function callStatusLabel(status: string) {
  switch (status) {
    case "completed":
      return t("成功");
    case "cancelled":
      return t("已取消");
    case "running":
      return t("进行中");
    case "error":
    case "failed":
      return t("失败");
    default:
      return status;
  }
}

export function CallTable({
  view = "attempt",
  calls,
  onDetails,
  sourceForCall,
  anchor,
  selectedId,
  onScrolled,
}: {
  calls: CallSummary[];
  view?: string;
  onDetails: (call: CallSummary) => void;
  sourceForCall?: (call: CallSummary) => string | null;
  anchor?: string;
  selectedId?: string | null;
  onScrolled?: (scrolled: boolean) => void;
}) {
  const { mode } = usePreferences();
  const expertColumns: DataTableColumn<CallSummary>[] =
    mode === "expert"
      ? [
          { key: "model", header: t("模型名称"), render: (call) => call.model_id },
          { key: "http", header: "HTTP", render: (call) => value(call.http_status) },
          { key: "total", header: "Total Token", render: (call) => value(call.total_tokens) },
          { key: "reasoning_effort", header: t("思考强度"), render: (call) => value(call.reasoning_effort) },
          {
            key: "fast",
            header: "Fast",
            render: (call) => (call.fast == null ? "-" : call.fast ? t("是") : t("否")),
          },
          {
            key: "call_kind",
            header: t("调用类型"),
            render: callKindLabel,
          },
          { key: "finish_reason", header: "Finish Reason", render: (call) => value(call.finish_reason) },
          { key: "ttfb", header: "TTFB", render: (call) => milliseconds(call.ttfb_ms) },
          { key: "ttfr", header: "TTFR", render: (call) => milliseconds(call.ttfr_ms) },
          { key: "ttft", header: "TTFT", render: (call) => milliseconds(call.ttft_ms) },
          { key: "input_tokens", header: "Input Token", render: (call) => value(call.input_tokens) },
          { key: "output_tokens", header: "Output Token", render: (call) => value(call.output_tokens) },
          { key: "cache_read", header: "Cache Read", render: (call) => value(call.cache_read_tokens) },
          { key: "cache_write", header: "Cache Write", render: (call) => value(call.cache_write_tokens) },
          { key: "reasoning_tokens", header: "Reasoning Token", render: (call) => value(call.reasoning_tokens) },
          { key: "message_count", header: t("消息数"), render: (call) => call.message_count },
          { key: "tool_count", header: t("工具数"), render: (call) => call.tool_count },
          { key: "detailed", header: t("详细记录"), render: (call) => (call.detailed ? t("是") : t("否")) },
          {
            key: "error_kind",
            header: "Error Kind",
            render: (call) => value(call.error_kind),
            title: (call) => call.error_kind ?? undefined,
          },
          {
            key: "error_message",
            header: "Error Message",
            render: (call) => value(call.error_message),
            title: (call) => call.error_message ?? undefined,
          },
          { key: "call_id", header: "Call ID", render: (call) => call.call_id, title: (call) => call.call_id },
          { key: "run_id", header: "Run ID", render: (call) => call.run_id, title: (call) => call.run_id },
          {
            key: "conversation_id",
            header: "Conversation ID",
            render: (call) => call.conversation_id,
            title: (call) => call.conversation_id,
          },
          { key: "call_index", header: "Call Index", render: (call) => call.provider_call_index },
        ]
      : [];
  const batches = groupCalls(calls, view);
  const today = new Date().toDateString();

  return (
    <div
      className={styles.list}
      onScrollCapture={(event) => onScrolled?.((event.target as HTMLElement).scrollTop > 0)}
    >
      <div className={styles.header} aria-hidden="true">
        <span>{t("时间")}</span>
        <span>{t("客户端")}</span>
        <span>
          {t("模型")} / {t("来源")}
        </span>
        <span>{t("耗时")}</span>
        <span>{t("状态")}</span>
      </div>
      <VirtualList
        items={batches}
        itemKey={(batch) => batch[0].call_id}
        estimatedItemHeight={56}
        className={styles.viewport}
        onReady={(list) => {
          const index = anchor ? batches.findIndex((batch) => batch.some((call) => call.call_id === anchor)) : -1;
          if (index >= 0) list.scrollToIndex(index, "center");
        }}
      >
        {(batch) => {
          const call = batch[0];
          const agent = mode === "expert" && call.call_id.startsWith("acp:") ? agentCallFields(call) : null;
          const rounds = groupCalls(batch, "round");
          const duration =
            batch.length === 1
              ? call.duration_ms
              : batch.every((c) => c.finished_at_ms != null || c.duration_ms != null)
                ? Math.max(...batch.map((c) => c.finished_at_ms ?? c.created_at_ms + c.duration_ms!)) -
                  Math.min(...batch.map((c) => c.created_at_ms))
                : null;
          const client = resolveCallClient(call);
          const source = sourceForCall?.(call);
          const route = callRouteLabel(call);
          const date = new Date(call.created_at_ms);
          const failed = ["error", "failed"].includes(call.status);
          const model = callModelLabel(call);
          const fullName = [model, source, route].filter(Boolean).join(" · ");
          return (
            <div className={styles.item}>
              <button
                className={styles.row}
                type="button"
                title={fullName}
                aria-current={call.call_id === selectedId ? "true" : undefined}
                onClick={() => onDetails(call)}
              >
                <time title={date.toLocaleString()} dateTime={date.toISOString()}>
                  {date.toTimeString().slice(0, 8)}
                  {date.toDateString() !== today && <small>{date.toLocaleDateString()}</small>}
                </time>
                <span className={styles.client}>
                  {typeof client.icon === "string" ? (
                    <Icon src={client.icon} />
                  ) : (
                    client.icon && <Icon icon={client.icon} />
                  )}
                  <span title={client.label}>{client.label}</span>
                </span>
                <span className={styles.model}>
                  <strong>{model}</strong>
                  <small>
                    {source && source !== route && (
                      <>
                        <span>{source}</span> ·{" "}
                      </>
                    )}
                    <span>{route}</span>
                  </small>
                </span>
                <span title={milliseconds(duration)}>
                  {duration != null && duration >= 1000
                    ? (duration / 1000).toFixed(2) + " s"
                    : milliseconds(duration)}
                </span>
                <span className={failed ? styles.failure : call.status === "running" ? styles.running : undefined}>
                  {callStatusLabel(call.status)}
                  {failed && call.http_status != null && <small>HTTP {call.http_status}</small>}
                </span>
              </button>
              {batch.length > 1 && (
                <details className={styles.extra}>
                  <summary>
                    {view === "session" ? t("展开会话") : t("展开请求")} ·{" "}
                    {t("{count} 轮请求", { count: rounds.length })} ·{" "}
                    {batch.every((c) => c.total_tokens != null)
                      ? batch.reduce((n, c) => n + (c.total_tokens ?? 0), 0).toLocaleString()
                      : "—"}{" "}
                    Token
                  </summary>
                  {[...rounds].reverse().map((round, index) => {
                    const item = round[0];
                    const row = (attempt: CallSummary, n: string) => (
                      <button
                        key={attempt.call_id}
                        type="button"
                        className={styles.round}
                        onClick={() => onDetails(attempt)}
                      >
                        <span>{n}</span>
                        <span>{callModelLabel(attempt)}</span>
                        <span>
                          {milliseconds(attempt.duration_ms)} · {callStatusLabel(attempt.status)}
                        </span>
                      </button>
                    );
                    return round.length === 1 ? (
                      row(item, String(index + 1))
                    ) : (
                      <details key={item.call_id} className={styles.extra}>
                        <summary>
                          {index + 1} · {callModelLabel(item)} · {callStatusLabel(item.status)}
                        </summary>
                        {[...round].reverse().map((c, i) => row(c, index + 1 + "." + (i + 1)))}
                      </details>
                    );
                  })}
                </details>
              )}
              {mode === "expert" && (
                <details className={styles.extra}>
                  <summary>{t("技术详情")}</summary>
                  <dl>
                    {(agent
                      ? [...agent.summary, ...agent.technical].map(([header, value]) => ({
                          key: header, header, render: () => value,
                        }))
                      : expertColumns
                    ).map((field) => (
                      <div key={field.key}>
                        <dt>{field.header}</dt>
                        <dd>{field.render(call)}</dd>
                      </div>
                    ))}
                  </dl>
                </details>
              )}
            </div>
          );
        }}
      </VirtualList>
    </div>
  );
}
