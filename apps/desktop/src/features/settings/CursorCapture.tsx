import { useEffect, useRef, useState } from "react";
import { diagnosticCapture } from "../../api/diagnostics";
import type { CaptureAction, CursorFinding, DiagnosticsCapture } from "../../api/generated";
import { Button } from "../../ui/Button";
import styles from "./RuntimeModeCard.module.scss";

export function useCursorCapture() {
  const [value, setValue] = useState<DiagnosticsCapture>();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState(false);
  const generation = useRef(0);
  const changing = useRef(false);

  async function refresh(action?: CaptureAction) {
    if (changing.current) return;
    const current = ++generation.current;
    if (action) {
      changing.current = true;
      setPending(true);
    }
    try {
      const next = await diagnosticCapture(action);
      if (current === generation.current) {
        setValue(next);
        setError(false);
      }
    } catch {
      if (current === generation.current) setError(true);
    } finally {
      if (action) {
        changing.current = false;
        setPending(false);
      }
    }
  }

  useEffect(() => {
    const read = () => void refresh();
    read();
    window.addEventListener("focus", read);
    return () => {
      generation.current++;
      window.removeEventListener("focus", read);
    };
  }, []);
  useEffect(() => {
    if (value?.state !== "recording" || pending || error) return;
    const timer = window.setTimeout(() => void refresh(), 2000);
    return () => window.clearTimeout(timer);
  }, [value, pending, error]);

  return { value, pending, error, refresh };
}

function findingText(finding: CursorFinding) {
  switch (finding) {
    case "no_traffic": return t("未观察到推理请求。请确认已复现问题，并检查 Cursor 接管和代理连接。");
    case "catalog_only": return t("已返回模型目录，但未观察到推理请求。请检查 Agent Host 的代理连接和协议。");
    case "empty_catalog": return t("模型目录中没有本地模型，请检查模型启用状态和 Cursor 使用权限。");
    case "catalog_failed": return t("模型目录请求失败，请刷新模型列表后重试。");
    case "passthrough": return t("有推理请求直接透传给 Cursor，请检查代理启动方式和协议。");
    case "unknown_model": return t("检测到未识别的模型 ID，请刷新目录并在新对话中重新选择模型。");
    case "protocol_error": return t("请求解析或选路失败，请检查 Cursor 版本和通信协议。");
    case "upstream_error": return t("Cursor 上游请求失败或响应中断。");
    case "local_failure": return t("本地请求处理失败，请对照调用记录检查供应商和模型。");
    case "local_completed": return t("观察到本地回合完成。");
    case "incomplete": return t("请求链路不完整，无法确定失败位置。");
    case "http_fallback": return t("已触发 HTTP/1.1 回退，实际协议以下次连接为准。");
    case "truncated": return t("事件较多，仅保留最近 512 条，较早的步骤可能缺失。");
  }
}

export function CaptureSummary({ value }: { value: DiagnosticsCapture }) {
  return <div className={styles.copy}>
    <strong>{value.state === "recent" ? t("近期 Cursor 诊断") : t("本次 Cursor 诊断")}</strong>
    <small>{t("目录响应 {catalog} 次 · 关联请求 {flows} 个 · 本地选路 {local} 次 · 官方选路 {official} 次 · 模型调用尝试 {attempts} 次", {
      catalog: value.catalog_responses, flows: value.inference_requests,
      local: value.local_routes, official: value.official_routes, attempts: value.model_attempts,
    })}</small>
    {value.findings.map((finding) => <small key={finding}>{findingText(finding)}</small>)}
  </div>;
}

export function CursorCapture({ capture, disabled }: { capture: ReturnType<typeof useCursorCapture>; disabled: boolean }) {
  const { value, pending, error, refresh } = capture;
  const busy = disabled || pending;
  const recording = value?.state === "recording";
  const finished = value?.state === "finished";
  return <div className={styles.row}>
    <div className={styles.copy}>
      {finished ? <>
        <CaptureSummary value={value} />
        <small>{t("诊断已结束。可在下方导出或预览上传。清除结果后恢复近期记录。")}</small>
      </> : <>
        <strong>{recording ? t("正在诊断 Cursor") : t("Cursor 请求诊断")}</strong>
        {recording ? <>
          <small>{t("请在 Cursor 中复现问题，再回来结束诊断。10 分钟后自动结束。")}</small>
          <small>{t("已记录 {seconds} 秒 · {count} 条事件", { seconds: Math.floor(value.duration_ms / 1000), count: value.event_count })}</small>
        </> : <small>{t("开始后仅分析本次复现。记录协议、阶段、耗时和匿名编号，不记录对话、源码或密钥。")}</small>}
      </>}
      {error && <small className={styles.error} role="alert">{t("无法更新诊断状态，请刷新后重试。")}</small>}
    </div>
    <div className={styles.actions}>
      {error ? <Button size="small" disabled={busy} onClick={() => void refresh()}>{t("刷新")}</Button>
        : !finished && <Button size="small" variant={recording ? "primary" : "secondary"} disabled={busy || !value}
          onClick={() => void refresh(recording ? "stop" : "start")}>
          {recording ? t("结束诊断") : t("开始诊断")}
        </Button>}
      {(recording || finished) && <Button size="small" disabled={busy} onClick={() => void refresh("discard")}>
        {recording ? t("取消诊断") : t("清除诊断结果")}
      </Button>}
    </div>
  </div>;
}
