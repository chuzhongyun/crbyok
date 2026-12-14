import { useState } from "react";
import type { CursorHarnessStatus } from "../../../api/generated";
import { useCursorHarness, useRestartCursor, useSetCursorAutoUpdate } from "../../../api/harness";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { Switch } from "../../../ui/Switch";
import { useMessage } from "../../../ui/message";
import styles from "./CursorAutoUpdateRow.module.scss";

export function CursorAutoUpdateRow({
  className,
  copyClassName,
  status: providedStatus,
  disabled = false,
}: {
  className?: string;
  copyClassName?: string;
  status?: CursorHarnessStatus | null;
  disabled?: boolean;
}) {
  const harnessQuery = useCursorHarness();
  const setAutoUpdateRequest = useSetCursorAutoUpdate();
  const restartCursorRequest = useRestartCursor();
  const message = useMessage();
  const [restartPrompt, setRestartPrompt] = useState<"enabled" | "disabled" | null>(null);

  const status = providedStatus ?? harnessQuery.data ?? null;
  const loaded = status !== null;
  const autoUpdateEnabled = status?.auto_update_enabled ?? true;
  const busy = disabled || !loaded || setAutoUpdateRequest.isPending;

  const toggleAutoUpdate = async (enabled: boolean) => {
    try {
      const next = await setAutoUpdateRequest.mutateAsync(enabled);
      if (next.cursor_running) {
        setRestartPrompt(enabled ? "enabled" : "disabled");
      } else {
        message(enabled ? t("已开启 Cursor 自动更新") : t("已关闭 Cursor 自动更新"));
      }
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const confirmRestartCursor = async () => {
    try {
      await restartCursorRequest.mutateAsync();
      setRestartPrompt(null);
      message(t("已重启 Cursor"));
    } catch (cause) {
      setRestartPrompt(null);
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const description = !loaded
    ? t("正在读取 Cursor 自动更新状态…")
    : autoUpdateEnabled
      ? t("当前允许自动更新。开启表示允许 Cursor 自动更新，关闭表示禁止自动更新（独立于代理接管）。")
      : t("当前禁止自动更新。开启表示允许 Cursor 自动更新，关闭表示禁止自动更新（独立于代理接管）。");

  return (
    <>
      <div className={className}>
        <div className={copyClassName}>
          <strong>{t("Cursor 自动更新")}</strong>
          <small>{description}</small>
        </div>
        <span className={styles.control}>
          {loaded && (
            <span className={[styles.stateLabel, autoUpdateEnabled && styles.enabled].filter(Boolean).join(" ")}>
              {autoUpdateEnabled ? t("允许更新") : t("禁止更新")}
            </span>
          )}
          <Switch
            checked={autoUpdateEnabled}
            disabled={busy}
            label={t("Cursor 自动更新")}
            onChange={(enabled) => void toggleAutoUpdate(enabled)}
          />
        </span>
      </div>
      <ConfirmDialog
        open={restartPrompt !== null}
        busy={restartCursorRequest.isPending}
        title={
          restartPrompt === "enabled"
            ? t("Cursor 自动更新已开启，是否重启 Cursor？")
            : t("Cursor 自动更新已关闭，是否重启 Cursor？")
        }
        cancelLabel={t("稍后手动重启")}
        confirmLabel={restartCursorRequest.isPending ? t("正在重启…") : t("立即重启")}
        onCancel={() => {
          if (!restartCursorRequest.isPending) setRestartPrompt(null);
        }}
        onConfirm={() => void confirmRestartCursor()}
      >
        <p>{t("检测到 Cursor 正在运行，立即重启 Cursor 可使新的自动更新配置马上生效；你也可以稍后手动重启。")}</p>
      </ConfirmDialog>
    </>
  );
}
