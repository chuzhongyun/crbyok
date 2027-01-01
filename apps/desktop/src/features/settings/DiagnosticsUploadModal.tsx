import { useEffect, useRef, useState } from "react";
import { ControlRequestError, copyTextToClipboard } from "../../api/client";
import { cancelDiagnostics, previewDiagnostics, submitDiagnostics } from "../../api/diagnostics";
import type { DiagnosticsPreview } from "../../api/generated";
import { desktopPlatform } from "../../app/native/platform";
import { useI18n } from "../../i18n/store";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { Modal } from "../../ui/Modal";
import { CaptureSummary } from "./CursorCapture";
import styles from "./DiagnosticsUploadModal.module.scss";

function message(error: unknown, sending: boolean) {
  if (error instanceof ControlRequestError) {
    const details = error.details as { reason?: string; retry_after_seconds?: number } | null;
    if (error.status === 410) return t("预览已失效，请返回修改并重新检查。");
    if (error.status === 413) return t("诊断包过大，请减少附件后重新检查。");
    if (error.status === 429) return details?.retry_after_seconds
      ? t("上传过于频繁，请在 {seconds} 秒后重试。", { seconds: details.retry_after_seconds })
      : t("上传过于频繁，请稍后重试。");
    if (error.status === 503) return t("接收服务暂不可用，请稍后重试或离线导出。");
    if (details?.reason === "busy") return t("已有诊断任务，请稍后重试。");
    if (details?.reason === "invalid_input") return t("请检查备注内容和长度。");
    if (details?.reason === "rejected" || details?.reason === "conflict") return t("接收端拒绝了此次上传，请离线导出。");
  }
  return sending ? t("无法确认是否已收到。重试同一份报告可找回诊断码。") : t("无法生成诊断包，请检查本地配置及凭据访问权限。");
}

export function DiagnosticsUploadModal({ onClose }: { onClose: () => void }) {
  const { locale } = useI18n();
  const [note, setNote] = useState("");
  const [include, setInclude] = useState(false);
  const [preview, setPreview] = useState<DiagnosticsPreview>();
  const [code, setCode] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [copied, setCopied] = useState(false);
  const activeId = useRef("");
  const pending = useRef(false);
  const request = useRef<AbortController | null>(null);
  const mounted = useRef(true);
  const length = Array.from(note).length;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      const id = activeId.current;
      if (id) void cancelDiagnostics(id, request.current ? "stop" : "discard").catch(() => {});
      request.current?.abort();
    };
  }, []);

  function edit() {
    if (pending.current) return;
    const id = activeId.current;
    activeId.current = "";
    if (id) void cancelDiagnostics(id, "discard").catch(() => {});
    setError("");
    setPreview(undefined);
  }

  async function close() {
    const controller = request.current;
    if (!controller) { onClose(); return; }
    if (stopping) return;
    setStopping(true);
    try {
      const result = await cancelDiagnostics(activeId.current, "stop");
      if (result.report_id) setCode(result.report_id);
    } catch {
      controller.abort();
    } finally {
      setStopping(false);
    }
  }

  async function submit() {
    if (pending.current) return;
    setError("");
    if (code) {
      try { await copyTextToClipboard(code); setCopied(true); }
      catch { setError(t("复制失败，请手动选择诊断码。")); }
      return;
    }
    pending.current = true;
    setBusy(true);
    try {
      if (preview) {
        request.current = new AbortController();
        const result = await submitDiagnostics(preview.preview_id, request.current.signal);
        setCode(result.report_id);
        setNote("");
        setPreview(undefined);
      } else {
        const value = await previewDiagnostics({ note, include_crash_summaries: include, locale });
        if (!mounted.current) {
          await cancelDiagnostics(value.preview_id, "discard");
          return;
        }
        activeId.current = value.preview_id;
        setPreview(value);
      }
    } catch (cause) {
      setError(message(cause, Boolean(preview)));
    } finally {
      request.current = null;
      pending.current = false;
      setBusy(false);
    }
  }

  return <Modal open title={t("上传诊断日志")} onClose={() => void close()} onSubmit={() => void submit()}
    closeLabel={code ? t("关闭") : busy && preview ? t("停止发送") : t("取消")}
    submitDisabled={busy || stopping || length > 2000}
    secondaryAction={preview && !busy && !code && <Button onClick={edit}>{t("返回修改")}</Button>}
    submitLabel={code ? (copied ? t("已复制") : t("复制诊断码")) : busy ? t("处理中…") :
      preview ? (error ? t("重试") : t("确认上传")) : t("检查内容")}>
    <div className={styles.body}>
      {code ? <>
        <strong className={styles.code}>{code}</strong>
        <span>{t("上传成功。反馈问题时请附上此诊断码。")}</span>
      </> : preview ? <>
        <strong>{t("将向 {host} 发送 {count} 个文件，ZIP 共 {bytes} 字节。", {
          host: preview.destination_host, count: preview.files.length, bytes: preview.zip_bytes,
        })}</strong>
        <CaptureSummary value={preview.capture} />
        <span>{t("读取了 {logs} 份日志，包含 {events} 条诊断事件。", {
          logs: preview.source_log_count, events: preview.event_count,
        })}</span>
        {include && <span>{t("系统摘要已收录 {included} 份，跳过 {omitted} 份。", {
          included: preview.included_count, omitted: preview.omitted_count,
        })}</span>}
        {preview.warnings.length > 0 && <span>{t("部分系统报告无法读取或扫描超时。")}</span>}
        <ul>{preview.files.map(file => <li key={file.name}>{file.name} · {file.bytes} B</li>)}</ul>
        {preview.sanitized_note && <div className={styles.note}>{preview.sanitized_note}</div>}
        <span>{t("请核对备注和文件清单。报告仅用于排障，保留 14 天，网络地址用于限流。停止发送无法撤回已收到的报告。")}</span>
      </> : <>
        <label>{t("问题描述（可选）")}
          <textarea rows={4} disabled={busy} value={note} onChange={e => setNote(e.target.value)} />
        </label>
        <small className={length > 2000 ? styles.error : undefined}>{length} / 2000</small>
        {desktopPlatform() !== "linux" && <Checkbox checked={include} disabled={busy} onChange={setInclude}
          label={t("附带最近 7 天的 CR BYOK 崩溃或卡死摘要（不发送原始报告）")} />}
        <span>{t("下一步在本机检查状态、日志、匿名请求链路和备注。请勿填写密钥、个人信息或对话内容。")}</span>
      </>}
      {error && <span className={styles.error} role="alert">{error}</span>}
    </div>
  </Modal>;
}
