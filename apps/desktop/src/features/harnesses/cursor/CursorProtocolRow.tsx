import type { CursorHarnessStatus } from "../../../api/generated";
import { useSetCursorHttp2 } from "../../../api/harness";
import { Switch } from "../../../ui/Switch";
import { useMessage } from "../../../ui/message";
import styles from "../HarnessPage.module.scss";

export function CursorProtocolRow({ status, disabled }: {
  status: CursorHarnessStatus | null;
  disabled: boolean;
}) {
  const update = useSetCursorHttp2();
  const message = useMessage();
  const preferred = status?.http2_preferred ?? true;

  const change = async (enabled: boolean) => {
    try {
      const next = await update.mutateAsync(enabled);
      message(next.proxy_url
        ? t("协议偏好已保存，请重启 Cursor 后新建对话验证。")
        : t("协议偏好已保存，将在下次开启接管时生效。"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  return (
    <label className={styles.row}>
      <span className={styles.rowLabel}>
        <strong>{t("Cursor 通信协议")}</strong>
        <small>
          {t("适用于普通 IDE 和 Agents Window 中的 Agent。")}{" "}
          {status?.agent_busy
            ? t("Agent 任务进行中，请等待任务结束后再切换。")
            : status?.http1_fallback
              ? t("已保留 HTTP/2 偏好。下次连接将使用 HTTP/1.1，重启 Cursor 后新建对话即可验证。")
              : t("优先使用 HTTP/2，遇到旧版 Cursor 或协议不兼容时自动回退到 HTTP/1.1。关闭后固定使用 HTTP/1.1。")}
        </small>
        {status?.proxy_url && (
          <small aria-live="polite">
            {status.last_agent_http_version
              ? t("最近一次 Agent 请求使用 {protocol}", { protocol: status.last_agent_http_version })
              : t("等待 Agent 请求以确认实际协议")}
          </small>
        )}
      </span>
      <span className={styles.rowValue}>
        <span>{preferred ? t("HTTP/2 优先") : "HTTP/1.1"}</span>
        <Switch
          label={t("优先使用 HTTP/2")}
          checked={preferred}
          disabled={!status || disabled || status.agent_busy || update.isPending}
          onChange={(enabled) => void change(enabled)}
        />
      </span>
    </label>
  );
}
