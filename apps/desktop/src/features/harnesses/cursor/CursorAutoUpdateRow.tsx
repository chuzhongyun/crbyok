import { useState } from "react";
import type { CursorHarnessStatus } from "../../../api/generated";
import { useCursorHarness, useRestartCursor, useSetCursorAutoUpdate } from "../../../api/harness";
import { CursorRestartDialog } from "./CursorRestartDialog";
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

  const confirmRestartCursor = async (useLocalProxy: boolean) => {
    try {
      await restartCursorRequest.mutateAsync(useLocalProxy);
      setRestartPrompt(null);
      message(useLocalProxy ? t("已通过代理启动 Cursor，请新建本地对话并检查调用记录。") : t("已重启 Cursor"));
    } catch (cause) {
      setRestartPrompt(null);
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const description = !loaded
    ? t("正在读取 Cursor 自动更新状态…")
    : autoUpdateEnabled
      ? t("当前允许自动更新")
      : t("当前禁止自动更新");

  return (
    <>
      <label className={className}>
        <span className={copyClassName}>
          <strong>{t("Cursor 自动更新")}</strong>
          {!loaded && <small>{description}</small>}
        </span>
        <span className={styles.control}>
          {loaded && (
            <span className={styles.stateLabel}>
              {description}
            </span>
          )}
          <Switch
            checked={autoUpdateEnabled}
            disabled={busy}
            label={t("Cursor 自动更新")}
            onChange={(enabled) => void toggleAutoUpdate(enabled)}
          />
        </span>
      </label>
      {restartPrompt !== null && (
        <CursorRestartDialog
          status={status}
          busy={restartCursorRequest.isPending}
          title={
            restartPrompt === "enabled"
              ? t("Cursor 自动更新已开启，是否重启 Cursor？")
              : t("Cursor 自动更新已关闭，是否重启 Cursor？")
          }
          onCancel={() => setRestartPrompt(null)}
          onConfirm={confirmRestartCursor}
        >
          <p>{t("检测到 Cursor 正在运行，立即重启 Cursor 可使新的自动更新配置马上生效；你也可以稍后手动重启。")}</p>
        </CursorRestartDialog>
      )}
    </>
  );
}
