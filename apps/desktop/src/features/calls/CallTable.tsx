import type { CallSummary } from "../../api/generated";
import { usePreferences } from "../../app/preferences";
import controls from "../../ui/Controls.module.scss";
import { DataTable, type DataTableColumn } from "../../ui/DataTable";
import { Icon } from "../../ui/Icon";
import { SourceBadge } from "../../ui/SourceBadge";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import { eyeIcon } from "../../ui/icons";
import { resolveCallClient } from "./callSource";
import styles from "./CallTable.module.scss";

const value = (input: string | number | null | undefined) => input ?? "-";
const milliseconds = (input: number | null | undefined) => input == null ? "-" : `${input} ms`;

export function callRouteLabel(call: Pick<CallSummary, "route" | "provider_type">): string {
  if (call.route === "cursor_official") return t("Cursor 官方");
  if (call.route === "plugin" || call.provider_type === "plugin") return t("插件");
  return "BYOK";
}

/**
 * Call history table.
 *
 * Simple mode displays 9 core columns; expert mode appends latency breakdown,
 * cache token split, message/tool counts, error fields, and internal IDs.
 */
export function CallTable({
  calls,
  onDetails,
  sourceForCall,
}: {
  calls: CallSummary[];
  onDetails: (call: CallSummary) => void;
  sourceForCall?: (call: CallSummary) => string | null;
}) {
  const { mode } = usePreferences();
  const isExpert = mode === "expert";

  const coreColumns: DataTableColumn<CallSummary>[] = [
    {
      key: "status",
      header: t("状态"),
      render: (call) => (
        <span className={[styles.status, styles[call.status]].filter(Boolean).join(" ")}>
          {call.status}
        </span>
      ),
    },
    {
      key: "client",
      header: t("客户端"),
      render: (call) => {
        const client = resolveCallClient(call);
        return (
          <span className={styles.clientCell}>
            {typeof client.icon === "string"
              ? <Icon src={client.icon} size="1.05em" />
              : client.icon
                ? <Icon icon={client.icon} size="1.05em" />
                : null}
            <span>{client.label}</span>
          </span>
        );
      },
      title: (call) => resolveCallClient(call).label,
    },
    {
      key: "display_name",
      header: t("显示名称"),
      render: (call) => {
        const source = sourceForCall?.(call);
        return (
          <span className={styles.modelCell}>
            <span className={styles.modelName}>{call.display_name}</span>
            {source && <SourceBadge label={source} compact />}
          </span>
        );
      },
      title: (call) => {
        const source = sourceForCall?.(call);
        return source ? `${call.display_name} (${source})` : call.display_name;
      },
    },
    {
      key: "created_at",
      header: t("时间"),
      render: (call) => new Date(call.created_at_ms).toLocaleString(),
    },
    {
      key: "model_id",
      header: t("模型名称"),
      render: (call) => call.model_id,
      title: (call) => call.model_id,
    },
    {
      key: "route",
      header: t("路由"),
      render: (call) => callRouteLabel(call),
    },
    {
      key: "http",
      header: "HTTP",
      render: (call) => value(call.http_status),
    },
    {
      key: "duration",
      header: t("耗时"),
      render: (call) => milliseconds(call.duration_ms),
    },
    {
      key: "total_tokens",
      header: "Total Token",
      render: (call) => value(call.total_tokens),
    },
  ];

  const expertColumns: DataTableColumn<CallSummary>[] = [
    { key: "reasoning_effort", header: t("思考强度"), render: (call) => value(call.reasoning_effort) },
    { key: "fast", header: "Fast", render: (call) => call.fast == null ? "-" : call.fast ? t("是") : t("否") },
    { key: "call_kind", header: t("调用类型"), render: (call) => call.call_kind === "cursor_official" ? t("Cursor 官方") : "LLM" },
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
    { key: "error_kind", header: "Error Kind", render: (call) => value(call.error_kind), title: (call) => call.error_kind ?? undefined },
    { key: "error_message", header: "Error Message", render: (call) => value(call.error_message), title: (call) => call.error_message ?? undefined },
    { key: "call_id", header: "Call ID", render: (call) => call.call_id, title: (call) => call.call_id },
    { key: "run_id", header: "Run ID", render: (call) => call.run_id, title: (call) => call.run_id },
    { key: "conversation_id", header: "Conversation ID", render: (call) => call.conversation_id, title: (call) => call.conversation_id },
    { key: "call_index", header: "Call Index", render: (call) => call.provider_call_index },
  ];

  const actionsColumn: DataTableColumn<CallSummary> = {
    key: "actions",
    header: t("操作"),
    sticky: "right",
    render: (call) => (
      <TooltipTrigger label={t("查看详情")}>
        <button
          className={controls.iconButton}
          aria-label={t("查看详情")}
          onClick={() => onDetails(call)}
        >
          <Icon icon={eyeIcon} size="1.1em" />
        </button>
      </TooltipTrigger>
    ),
  };

  const columns = isExpert
    ? [...coreColumns, ...expertColumns, actionsColumn]
    : [...coreColumns, actionsColumn];

  return (
    <DataTable
      rows={calls}
      columns={columns}
      rowKey={(call) => call.call_id}
      minWidth={isExpert ? 4300 : 1240}
    />
  );
}
