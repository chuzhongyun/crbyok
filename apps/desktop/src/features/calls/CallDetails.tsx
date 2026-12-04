import { useEffect, useState } from "react";
import type { CallRequest, CallResponseChunk, CallSummary, CursorTraceDetail } from "../../api/generated";
import { Button } from "../../ui/Button";
import { JsonEditor } from "../../ui/JsonEditor";
import { Tabs, type TabItem } from "../../ui/Tabs";
import { callRouteLabel } from "./CallTable";
import styles from "./CallDetails.module.scss";

const show = (value: string | number | null | undefined) => value ?? "-";
const timing = (value: number | null | undefined) => value == null ? "-" : `${value} ms`;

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
  request,
  chunks,
  totalChunks,
  hasMoreChunks = false,
  loadingMoreChunks = false,
  onLoadMoreChunks,
  trace,
}: {
  call: CallSummary;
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

  const fields: Array<[string, string | number]> = [
    ["Call ID", call.call_id],
    [t("调用类型"), call.call_kind === "cursor_official" ? t("Cursor 官方") : "LLM"],
    [t("路由"), callRouteLabel(call)],
    ["Run ID", call.run_id],
    ["Conversation ID", call.conversation_id],
    [t("上游调用序号"), call.provider_call_index],
    [t("模型 ID"), show(call.model_hash)],
    [t("上游类型"), call.provider_type],
    [t("上游地址"), call.provider_url],
    [t("最终请求类型"), call.request_type],
    [t("最终请求地址"), call.request_url],
    ["Model ID", call.model_id],
    [t("显示名称"), call.display_name],
    [t("思考强度"), show(call.reasoning_effort)],
    ["Fast", call.fast == null ? "-" : call.fast ? t("是") : t("否")],
    [t("状态"), call.status],
    ["Finish Reason", show(call.finish_reason)],
    ["HTTP Status", show(call.http_status)],
    ["Created At", `${call.created_at_ms} · ${new Date(call.created_at_ms).toLocaleString()}`],
    [t("耗时"), timing(call.duration_ms)],
    ["TTFB", timing(call.ttfb_ms)],
    ["TTFR", timing(call.ttfr_ms)],
    ["TTFT", timing(call.ttft_ms)],
    ["Input Token", show(call.input_tokens)],
    ["Output Token", show(call.output_tokens)],
    ["Total Token", show(call.total_tokens)],
    ["Cache Read Token", show(call.cache_read_tokens)],
    ["Cache Write Token", show(call.cache_write_tokens)],
    ["Reasoning Token", show(call.reasoning_tokens)],
    [t("消息数"), call.message_count],
    [t("工具数"), call.tool_count],
    [t("详细记录"), call.detailed ? t("是") : t("否")],
    ["Error Kind", show(call.error_kind)],
    ["Error Message", show(call.error_message)],
  ];

  const tabs: TabItem[] = [
    { value: "call", label: t("调用信息"), content: <section>
      <dl className={styles.details}>{fields.map(([label, value]) => <div key={label}><dt>{label}</dt><dd><code>{value}</code></dd></div>)}</dl>
    </section> },
    { value: "request", label: t("请求"), content: <section>
      {request ? <>
        <div className={styles.meta}>{t("字节数")}：{request.byte_count}</div>
        <h4>{t("请求头")}</h4><JsonEditor ariaLabel={t("请求头")} value={formattedHeaders} readOnly />
        <h4>{t("请求体")}</h4><JsonEditor ariaLabel={t("请求体")} value={formattedBody} readOnly detail />
      </> : <div className={styles.empty}>{t("未记录请求内容，请开启详细记录后重试。")}</div>}
    </section> },
    { value: "response", label: t("响应流"), content: <section>
      {chunks.length > 0 ? <>
        <div className={styles.meta}>
          {t("已加载 {loaded} / {total} 个分块", { loaded: chunks.length, total: totalCount })} · {t("字节数")}：{loadedBytes}
        </div>
        <div className={styles.chunkList} role="log" aria-label={t("响应流")}>
          {chunks.map((chunk) => (
            <article key={chunk.seq} className={styles.chunk}>
              <header className={styles.chunkHeader}>
                <span>#{chunk.seq}</span>
                <span>+{chunk.received_offset_ms} ms · {chunk.byte_count} B</span>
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
      </> : <div className={styles.empty}>{t("未记录响应内容，请开启详细记录后重试。")}</div>}
    </section> },
  ];

  if (trace) tabs.push({ value: "cursor-trace", label: t("Cursor 追踪"), content: <section>
      <div className={styles.meta}>
        Request ID：{trace.trace.request_id} · {t("工件数")}：{trace.artifacts.length}
      </div>
      <JsonEditor
        ariaLabel={t("Cursor 追踪")}
        value={formattedTrace}
        readOnly
        detail
      />
    </section> });

  return <div className={styles.root}><Tabs items={tabs} /></div>;
}
