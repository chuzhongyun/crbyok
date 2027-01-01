import { useId, useState } from "react";
import type { CursorHarnessStatus, MoltenRelayState } from "../../../api/generated";
import { useCursorHarness, useRestartCursor, useSetCursorMoltenRelay } from "../../../api/harness";
import { CursorRestartDialog } from "./CursorRestartDialog";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { Switch } from "../../../ui/Switch";
import { useMessage } from "../../../ui/message";
import harnessStyles from "../HarnessPage.module.scss";
import styles from "./CursorAutoUpdateRow.module.scss";

function stateBadge(state: MoltenRelayState): { label: string; className?: string } {
  switch (state) {
    case "applied":
      return { label: t("已生效"), className: styles.enabled };
    case "pending_takeover":
      return { label: t("待开启接管") };
    case "outdated":
      return { label: t("需重新启用"), className: harnessStyles.statusWarning };
    case "native_supported":
      return { label: t("已原生支持"), className: harnessStyles.statusSuccess };
    case "not_installed":
      return { label: t("未检测到") };
    case "permission_denied":
      return { label: t("无写入权限"), className: harnessStyles.statusDanger };
    case "unsupported_bundle":
      return { label: t("暂不支持"), className: harnessStyles.statusWarning };
    case "disabled":
    default:
      return { label: t("未开启") };
  }
}

function stateDescription(
  loaded: boolean,
  configured: boolean,
  state: MoltenRelayState,
): string {
  if (!loaded) {
    return t("正在检测状态…");
  }
  switch (state) {
    case "applied":
      return t("已开启，支持在 Beta Agents Window（本机与 SSH / WSL 远端会话）中使用本地模型。随时关闭即可自动恢复原状。");
    case "pending_takeover":
      return t("已开启，将在开启 Cursor 接管后自动生效。");
    case "outdated":
      return t("Cursor 更新后需要重新启用，点击「重新应用」即可恢复。");
    case "native_supported":
      return t("当前版本 Cursor 已自带远端会话支持，无需额外开启。");
    case "not_installed":
      return t("未检测到对应组件，普通窗口的 Remote-SSH 不受影响。");
    case "permission_denied":
      return t("缺少 Cursor 安装目录的写入权限，请检查目录权限或使用管理员权限重试。");
    case "unsupported_bundle":
      return t("暂不支持当前 Cursor 版本，已自动跳过，不影响常规接管。");
    case "disabled":
    default:
      if (!configured) {
        return t("在 Beta Agents Window 中连接 SSH 或 WSL 主机时开启即可使用本地模型；普通窗口的 Remote-SSH 已默认可用。");
      }
      return t("当前已关闭，不会改动本机 Cursor 文件；普通窗口的 Remote-SSH 已默认可用。");
  }
}

export function CursorMoltenRelayRow({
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
  const switchId = useId();
  const harnessQuery = useCursorHarness();
  const setMoltenRelayRequest = useSetCursorMoltenRelay();
  const restartCursorRequest = useRestartCursor();
  const message = useMessage();
  const [confirmEnableOpen, setConfirmEnableOpen] = useState(false);
  const [restartPrompt, setRestartPrompt] = useState<"enabled" | "disabled" | null>(null);

  const status = providedStatus ?? harnessQuery.data ?? null;
  const loaded = status !== null;
  const moltenRelayEnabled = status?.molten_relay_enabled ?? false;
  const moltenRelayConfigured = status?.molten_relay_configured ?? false;
  const moltenRelayState: MoltenRelayState = status?.molten_relay_state ?? "disabled";
  const unconfiguredNotice = loaded && !moltenRelayConfigured && moltenRelayState === "disabled";
  const outdatedNotice = loaded && moltenRelayEnabled && moltenRelayState === "outdated";
  const needsAttention = unconfiguredNotice || outdatedNotice;
  const switchUnavailable =
    moltenRelayState === "native_supported" || moltenRelayState === "not_installed";
  const busy = disabled || !loaded || setMoltenRelayRequest.isPending;

  const applyMoltenRelay = async (enabled: boolean, options?: { silentConfirmOff?: boolean }) => {
    const previouslyApplied = moltenRelayState === "applied";
    try {
      const next = await setMoltenRelayRequest.mutateAsync(enabled);
      if (enabled) {
        if (next.molten_relay_state === "applied" && next.cursor_running) {
          setRestartPrompt("enabled");
        } else if (next.molten_relay_state === "applied") {
          message(t("已开启 Beta Agents Window 远端会话支持"));
        } else if (next.molten_relay_state === "pending_takeover") {
          message(t("已保存，开启 Cursor 接管后自动生效"));
        } else if (next.molten_relay_state === "native_supported") {
          message(t("当前 Cursor 已原生支持，无需开启"));
        } else if (next.molten_relay_state === "permission_denied") {
          message(t("没有 Cursor 安装目录的写入权限，开启失败"), { duration: 5000 });
        } else if (next.molten_relay_state === "unsupported_bundle") {
          message(t("暂不支持当前 Cursor 版本，已自动跳过"), { duration: 5000 });
        } else {
          message(t("设置已更新"));
        }
      } else if (options?.silentConfirmOff) {
        message(t("已保持关闭，不会改动本机 Cursor 文件"));
      } else if (previouslyApplied && next.cursor_running) {
        setRestartPrompt("disabled");
      } else {
        message(t("已关闭并恢复本机 Cursor 文件"));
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

  const badge = stateBadge(moltenRelayState);
  const description = stateDescription(loaded, moltenRelayConfigured, moltenRelayState);

  return (
    <>
      <div className={className}>
        <label htmlFor={switchId} className={copyClassName}>
          <strong className={harnessStyles.cardActions}>
            <span>{t("Beta Agents Window 远端会话")}</span>
            {needsAttention && (
              <span
                className={harnessStyles.runtimeDot}
                data-danger
                data-molten-relay-dot
                aria-hidden="true"
              />
            )}
          </strong>
          <small>{description}</small>
        </label>
        <span className={styles.control}>
          {unconfiguredNotice && (
            <button
              type="button"
              className={harnessStyles.textButton}
              disabled={busy}
              onClick={() => void applyMoltenRelay(false, { silentConfirmOff: true })}
            >
              {t("保持关闭")}
            </button>
          )}
          {outdatedNotice && (
            <button
              type="button"
              className={harnessStyles.textButton}
              disabled={busy}
              onClick={() => void applyMoltenRelay(true)}
            >
              {t("重新应用")}
            </button>
          )}
          {loaded && (
            <label htmlFor={switchId} aria-live="polite" className={[styles.stateLabel, badge.className].filter(Boolean).join(" ")}>
              {setMoltenRelayRequest.isPending ? t("正在应用…") : badge.label}
            </label>
          )}
          <Switch
            id={switchId}
            checked={moltenRelayEnabled}
            disabled={busy || switchUnavailable}
            label={t("Beta Agents Window 远端会话")}
            onChange={(enabled) => {
              if (enabled) {
                setConfirmEnableOpen(true);
              } else {
                void applyMoltenRelay(false);
              }
            }}
          />
        </span>
      </div>

      <ConfirmDialog
        open={confirmEnableOpen}
        busy={setMoltenRelayRequest.isPending}
        title={t("开启 Beta Agents Window 远端会话支持？")}
        cancelLabel={t("取消")}
        confirmLabel={setMoltenRelayRequest.isPending ? t("正在应用…") : t("确认开启")}
        onCancel={() => {
          if (!setMoltenRelayRequest.isPending) setConfirmEnableOpen(false);
        }}
        onConfirm={() => {
          setConfirmEnableOpen(false);
          void applyMoltenRelay(true);
        }}
      >
        <div className={harnessStyles.dialogBody}>
          <p>{t("开启后，在 Beta Agents Window 中连接 SSH 或 WSL 主机时，也能正常使用本地配置的模型与插件，远端服务器无需做任何设置。")}</p>
          <p>{t("此功能会临时修改本机 Cursor 程序文件，在 macOS 上可能影响自动更新。升级 Cursor 前或不再需要时，随时关闭即可自动恢复原状；仅在普通 Cursor 窗口使用 Remote-SSH 无需开启。")}</p>
        </div>
      </ConfirmDialog>

      {restartPrompt !== null && (
        <CursorRestartDialog
          status={status}
          busy={restartCursorRequest.isPending}
          title={
            restartPrompt === "enabled"
              ? t("远端会话支持已生效，是否重启 Cursor？")
              : t("已恢复 Cursor 原始文件，是否重启 Cursor？")
          }
          onCancel={() => setRestartPrompt(null)}
          onConfirm={confirmRestartCursor}
        >
          <p>{t("检测到 Cursor 正在运行，立即重启即可生效；也可以稍后手动重启。")}</p>
        </CursorRestartDialog>
      )}
    </>
  );
}
