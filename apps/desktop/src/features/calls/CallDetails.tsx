import { destination, groupPage, settingsPage } from "../../routes/destinations";
import { RouteLog } from "../routing-groups/RouteLog";
import { useEffect, useState, type ReactNode } from "react";
import type { CallRequest, CallResponseChunk, CallSummary, CursorTraceDetail } from "../../api/generated";
import { Button } from "../../ui/Button";
import { JsonEditor } from "../../ui/JsonEditor";
import { SourceBadge } from "../../ui/SourceBadge";
import { Tabs, type TabItem } from "../../ui/Tabs";
import { callRouteLabel, callStatusLabel } from "./CallTable";
import { agentCallFields, callKindLabel, resolveCallClient } from "./callSource";
import styles from "./CallDetails.module.scss";

const show = (value: string | number | null | undefined) => value ?? "-";
const timing = (value: number | null | undefined) => (value == null ? "-" : `${value} ms`);

let formatRequestSeq = 0;

/** Formats a JSON value in a Web Worker when available so large bodies never block main-thread frames. */
function useFormattedJson(value: unknown, enabled: boolean): string {
  const [text, setText] = useState("");

  useEffect(() => {
    if (!enabled || value === null || value === undefined) {
      setText("");
      return;
    }
    if (typeof Worker === "undefined") {
      setText(typeof value === "string" ? value : JSON.stringify(value, null, 2));
      return;
    }
    let active = true;
    let worker: Worker | null = null;
    try {
      worker = new Worker(new URL("./jsonFormat.worker.ts", import.meta.url), { type: "module" });
      const id = ++formatRequestSeq;
      worker.onmessage = (event: MessageEvent<{ id: number; formatted: string }>) => {
        if (active && event.data.id === id) setText(event.data.formatted);
      };
      worker.onerror = () => {
        if (active) setText(typeof value === "string" ? value : JSON.stringify(value, null, 2));
      };
      worker.postMessage({ id, value });
    } catch {
      setText(typeof value === "string" ? value : JSON.stringify(value, null, 2));
    }
    return () => {
      active = false;
      worker?.terminate();
    };
  }, [value, enabled]);

  return text;
}

export function CallDetails({
  call,
  sourceLabel,
  go,
  sourcePath,
  request,
  chunks,
  totalChunks,
  hasMoreChunks = false,
  loadingMoreChunks = false,
  onLoadMoreChunks,
  trace,
  onTabChange,
  panelState,
}: {
  onTabChange?: (value: string) => void;
  panelState?: ReactNode;
  call: CallSummary;
  go?: (path: string) => void;
  sourcePath?: string;
  sourceLabel?: string | null;
  request: CallRequest | null;
  chunks: CallResponseChunk[];
  totalChunks?: number;
  hasMoreChunks?: boolean;
  loadingMoreChunks?: boolean;
  onLoadMoreChunks?: () => void;
  trace: CursorTraceDetail | null;
}) {
  const formattedHeaders = useFormattedJson(request?.headers, Boolean(request));
  const formattedBody = useFormattedJson(request?.body, Boolean(request));
  const formattedTrace = useFormattedJson(trace, Boolean(trace));
  const loadedBytes = chunks.reduce((total, chunk) => total + chunk.byte_count, 0);
  const totalCount = totalChunks ?? chunks.length;

  const clientInfo = resolveCallClient(call);
  const acp = call.call_id.startsWith("acp:");
  const agent = acp ? agentCallFields(call) : null;
  const hasHeaders = !acp || Object.keys(request?.headers ?? {}).length > 0;
  const fields: Array<[string, ReactNode]> = agent ? [
    [t("显示名称"), <code>{call.display_name || call.model_id}</code>],
    [t("客户端"), <SourceBadge label={clientInfo.label} />],
    ...(sourceLabel ? [[t("来源"), <SourceBadge label={sourceLabel} />] as [string, ReactNode]] : []),
    [t("状态"), <code>{callStatusLabel(call.status)}</code>],
    ...[...agent.summary, ...agent.technical].map(
      ([label, value]): [string, ReactNode] => [label, <code>{value}</code>],
    ),
  ] : [
    ...(call.routing
      ? ([
          [t("路由组"), <code>{call.routing.group_name}</code>],
          [t("实际模型"), <code>{call.display_name || call.model_id}</code>],
          [t("路由组 ID"), <code>group/{call.routing.slug}</code>],
          [t("上游模型 ID"), <code>{call.model_id}</code>],
          [t("路由结果"), <RouteLog trace={call.routing} callId={call.call_id} />],
        ] as [string, ReactNode][])
      : []),
    ["Call ID", <code>{call.call_id}</code>],
    [t("客户端"), <SourceBadge key="client" label={clientInfo.label} />],
    [t("调用类型"), <code>{callKindLabel(call)}</code>],
    [t("路由"), <code>{callRouteLabel(call)}</code>],
    ...(sourceLabel ? [[t("来源"), <SourceBadge key="source" label={sourceLabel} />] as [string, ReactNode]] : []),
    ["Run ID", <code>{call.run_id}</code>],
    ["Conversation ID", <code>{call.conversation_id}</code>],
    [t("上游调用序号"), <code>{call.provider_call_index}</code>],
    [t("模型 ID"), <code>{show(call.model_hash)}</code>],
    ...(call.routing
      ? ([
          [
            t("路由请求"),
            <code>
              {call.routing.request_id} · {call.routing.duration_ms} ms
            </code>,
          ],
        ] as [string, ReactNode][])
      : []),
    ...(call.failover
      ? ([
          [
            t("备用线路"),
            <code>
              {call.failover.requested_provider} → {call.failover.actual_provider}
            </code>,
          ],
          [
            t("切换原因"),
            <code>
              {call.failover.reason === "cooldown"
                ? t("主线路冷却中")
                : call.failover.reason === "connect"
                  ? t("连接失败")
                  : "HTTP " + call.failover.reason}
            </code>,
          ],
          [t("主线路调用 ID"), <code>{show(call.failover.primary_call_id)}</code>],
        ] as [string, ReactNode][])
      : []),
    [t("上游类型"), <code>{call.provider_type}</code>],
    [t("上游地址"), <code>{call.provider_url}</code>],
    [t("最终请求类型"), <code>{call.request_type}</code>],
    [t("最终请求地址"), <code>{call.request_url}</code>],
    ...(!call.routing
      ? ([
          [t("上游模型 ID"), <code>{call.model_id}</code>],
          [t("显示名称"), <code>{call.display_name}</code>],
        ] as [string, ReactNode][])
      : []),
    [t("思考强度"), <code>{show(call.reasoning_effort)}</code>],
    ["Fast", <code>{call.fast == null ? "-" : call.fast ? t("是") : t("否")}</code>],
    [t("状态"), <code>{call.routing && call.routing.steps.filter(step=>step.call_id).length>1 ? t("本次调用")+" · " : ""}{callStatusLabel(call.status)}</code>],
    ["Finish Reason", <code>{show(call.finish_reason)}</code>],
    ...(clientInfo.kind === "cursor"
      ? [[t("Cursor HTTP 版本"), <code>{call.cursor_http_version ?? t("未记录")}</code>] as [string, ReactNode]]
      : []),
    ["HTTP Status", <code>{show(call.http_status)}</code>],
    ["Created At", <code>{`${call.created_at_ms} · ${new Date(call.created_at_ms).toLocaleString()}`}</code>],
    [t("耗时"), <code>{timing(call.duration_ms)}</code>],
    ["TTFB", <code>{timing(call.ttfb_ms)}</code>],
    ["TTFR", <code>{timing(call.ttfr_ms)}</code>],
    ["TTFT", <code>{timing(call.ttft_ms)}</code>],
    ["Input Token", <code>{show(call.input_tokens)}</code>],
    ["Output Token", <code>{show(call.output_tokens)}</code>],
    ["Total Token", <code>{show(call.total_tokens)}</code>],
    ["Cache Read Token", <code>{show(call.cache_read_tokens)}</code>],
    ["Cache Write Token", <code>{show(call.cache_write_tokens)}</code>],
    ["Reasoning Token", <code>{show(call.reasoning_tokens)}</code>],
    [t("消息数"), <code>{call.message_count}</code>],
    [t("工具数"), <code>{call.tool_count}</code>],
    [t("详细记录"), <code>{call.detailed ? t("是") : t("否")}</code>],
    ...(call.redaction
      ? [
          [
            t("隐私脱敏"),
            <code key="redaction">
              {call.redaction.blocked
                ? t("已阻断（命中 {count} 处）", { count: call.redaction.total_masked })
                : call.redaction.rerouted_to
                  ? t("已改道至 {model}（命中 {count} 处）", {
                      model: call.redaction.rerouted_to,
                      count: call.redaction.total_masked,
                    })
                  : t("已脱敏 {masked} 处 · 已还原 {restored} 处", {
                      masked: call.redaction.total_masked,
                      restored: call.redaction.restored,
                    })}
            </code>,
          ] as [string, ReactNode],
        ]
      : []),
    ["Error Kind", <code>{show(call.error_kind)}</code>],
    ["Error Message", <code>{show(call.error_message)}</code>],
  ];

  const jump = (path: string, label: ReactNode) => (
    <a
      href={"#" + path}
      onClick={(e) => {
        if (!go || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        go(path);
      }}
    >
      {label}
    </a>
  );
  const primary = [
    t("路由组"),
    t("实际模型"),
    t("显示名称"),
    ...(acp ? [t("调用类型"), t("思考强度")] : []),
    t("来源"),
    t("客户端"),
    t("状态"),
    t("耗时"),
    "Total Token",
    t("路由结果"),
  ];
  const summary = fields
    .filter(([key]) => primary.includes(key))
    .sort((a, b) => primary.indexOf(a[0]) - primary.indexOf(b[0]));
  const technical = fields.filter(([key]) => !primary.includes(key));
  const renderFields = (values: typeof fields) => (
    <dl className={styles.details}>
      {values.map(([label, value]) => (
        <div key={label} className={label === t("路由结果") ? styles.route : undefined}>
          <dt>{label}</dt>
          <dd>
            {label === t("路由组") && call.routing
              ? jump(groupPage(call.routing.group_id), value)
              : label === t("来源") && sourcePath
                ? jump(sourcePath, value)
                : (label === t("实际模型") || label === t("显示名称")) &&
                    call.model_hash &&
                    !acp &&
                    call.call_kind === "provider_llm"
                  ? jump(destination("/models", { model: call.model_hash }), value)
                  : value}
          </dd>
        </div>
      ))}
    </dl>
  );
  const detailedLink = jump(settingsPage("advanced", "detailed"), t("详细模式"));
  const tabs: TabItem[] = [
    {
      value: "call",
      label: t("调用信息"),
      content: (
        <section>
          {renderFields(summary)}
          {call.http_status === 429 &&
            call.routing &&
            jump(groupPage(call.routing.group_id, "advanced", "rate-limit"), t("被限流时"))}
          {call.redaction?.blocked && jump(settingsPage("privacy", "privacy"), t("隐私与脱敏"))}
          {technical.length > 0 && (
            <details className={styles.technical}>
              <summary>{t("技术详情")}</summary>
              {renderFields(technical)}
            </details>
          )}
        </section>
      ),
    },
    {
      value: "request",
      label: t("请求"),
      content: (
        <section>
          {request ? (
            <>
              <div className={styles.meta}>
                {t("字节数")}：{request.byte_count}
              </div>
              {hasHeaders && (
                <>
                  <h4>{t("请求头")}</h4>
                  <JsonEditor ariaLabel={t("请求头")} value={formattedHeaders} readOnly />
                </>
              )}
              <h4>{t("请求体")}</h4>
              <JsonEditor ariaLabel={t("请求体")} value={formattedBody} readOnly detail />
            </>
          ) : (
            <div className={styles.empty}>
              {t("未采集请求内容，开启后仅记录后续调用。")} {detailedLink}
            </div>
          )}
        </section>
      ),
    },
    {
      value: "response",
      label: t("响应流"),
      content: (
        <section>
          {chunks.length > 0 ? (
            <>
              <div className={styles.meta}>
                {t("已加载 {loaded} / {total} 个分块", { loaded: chunks.length, total: totalCount })} ·{" "}
                {t("字节数")}：{loadedBytes}
                {call.redaction && (call.redaction.total_masked > 0 || call.redaction.restored > 0)
                  ? ` · ${t("此处展示上游原始占位符，客户端已自动还原")}`
                  : ""}
              </div>
              <div className={styles.chunkList} role="log" aria-label={t("响应流")}>
                {chunks.map((chunk) => (
                  <article key={chunk.seq} className={styles.chunk}>
                    <header className={styles.chunkHeader}>
                      <span>#{chunk.seq}</span>
                      <span>
                        +{chunk.received_offset_ms} ms · {chunk.byte_count} B
                      </span>
                    </header>
                    <pre className={styles.chunkBody}>{chunk.data}</pre>
                  </article>
                ))}
              </div>
              {hasMoreChunks && onLoadMoreChunks && (
                <div className={styles.loadMore}>
                  <Button size="small" disabled={loadingMoreChunks} onClick={onLoadMoreChunks}>
                    {loadingMoreChunks ? t("正在加载分块…") : t("加载更多分块")}
                  </Button>
                </div>
              )}
            </>
          ) : (
            <div className={styles.empty}>
              {t("未记录响应内容，请开启详细记录后重试。")} {detailedLink}
            </div>
          )}
        </section>
      ),
    },
  ];

  if (call.redaction) {
    const audit = call.redaction;
    tabs.push({
      value: "redaction",
      label: t("隐私脱敏"),
      content: (
        <section>
          <div className={styles.meta}>
            {t("已脱敏 {masked} 处 · 已还原 {restored} 处 · 告警 {warned} 处 · 未解析 {unresolved} 处", {
              masked: audit.total_masked,
              restored: audit.restored,
              warned: audit.total_warned,
              unresolved: audit.unresolved,
            })}
            {audit.blocked ? ` · ${t("已阻断")}` : ""}
            {audit.rerouted_to ? ` · ${t("已改道：{model}", { model: audit.rerouted_to })}` : ""}
            {audit.model_degraded ? ` · ${t("本地模型降级为纯规则")}` : ""}
          </div>
          {audit.items.length > 0 ? (
            <table className={styles.auditTable}>
              <thead>
                <tr>
                  <th>{t("分类")}</th>
                  <th>{t("来源")}</th>
                  <th>{t("前缀提示")}</th>
                  <th>{t("长度")}</th>
                  <th>{t("脱敏次数")}</th>
                  <th>{t("还原次数")}</th>
                  <th>{t("动作")}</th>
                  <th>{t("占位符")}</th>
                </tr>
              </thead>
              <tbody>
                {audit.items.map((item, idx) => (
                  <tr key={`${item.kind}-${item.placeholder}-${idx}`}>
                    <td>
                      <code>{item.kind}</code>
                    </td>
                    <td>
                      <code>{item.finder}</code>
                    </td>
                    <td>
                      <code>{item.head || "-"}</code>
                    </td>
                    <td>{item.len}</td>
                    <td>{item.count}</td>
                    <td>{item.restored}</td>
                    <td>
                      <code>{item.action}</code>
                    </td>
                    <td>
                      <code>{item.placeholder || "-"}</code>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <div className={styles.empty}>{t("无命中明细")}</div>
          )}
        </section>
      ),
    });
  }

  if (trace || (acp ? call.agent_details?.cursor_trace : onTabChange && clientInfo.kind === "cursor"))
    tabs.push({
      value: "cursor-trace",
      label: t("Cursor 追踪"),
      content: !trace ? (
        <div className={styles.empty}>{t("暂无数据")}</div>
      ) : (
        <section>
          <div className={styles.meta}>
            Request ID：{trace.trace.request_id} · {t("工件数")}：{trace.artifacts.length}
          </div>
          <JsonEditor ariaLabel={t("Cursor 追踪")} value={formattedTrace} readOnly detail />
        </section>
      ),
    });

  const visibleTabs = tabs.filter(({ value }) => {
    if (!acp) return true;
    if (value === "request") return request || call.agent_details?.request;
    if (value === "response") return chunks.length > 0 || call.agent_details?.response;
    return true;
  });
  if (visibleTabs.length === 1) return <div className={styles.root}>{visibleTabs[0].content}</div>;

  return (
    <div className={styles.root}>
      <Tabs
        onChange={onTabChange}
        items={
          panelState
            ? visibleTabs.map((tab) =>
                ["request", "response", "cursor-trace"].includes(tab.value)
                  ? { ...tab, content: panelState }
                  : tab,
              )
            : visibleTabs
        }
      />
    </div>
  );
}
