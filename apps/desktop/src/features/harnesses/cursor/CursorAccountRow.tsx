import { useState } from "react";
import type { CursorHarnessStatus, SwitchCursorAccountTarget } from "../../../api/generated";
import { useCursorHarness, useSwitchCursorAccount } from "../../../api/harness";
import { Button } from "../../../ui/Button";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { useMessage } from "../../../ui/message";

export function CursorAccountRow({
  className,
  copyClassName,
  valueClassName,
  status: providedStatus,
  disabled = false,
}: {
  className?: string;
  copyClassName?: string;
  valueClassName?: string;
  status?: CursorHarnessStatus | null;
  disabled?: boolean;
}) {
  const harnessQuery = useCursorHarness();
  const switchAccount = useSwitchCursorAccount();
  const message = useMessage();
  const [confirmTarget, setConfirmTarget] = useState<SwitchCursorAccountTarget | null>(null);

  const status = providedStatus ?? harnessQuery.data ?? null;
  const loaded = status !== null;
  const mode = status?.account_mode ?? "signed_out";
  const email = status?.account_email ?? null;
  const hasBackup = status?.has_real_account_backup ?? false;
  const busy = disabled || !loaded || switchAccount.isPending;

  const modeLabel = !loaded
    ? t("正在读取…")
    : mode === "real"
      ? (email ? t("真实账号（{email}）", { email }) : t("真实账号"))
      : mode === "virtual"
        ? t("虚拟账号（{email}）", { email: email ?? "cursor@ai.com" })
        : t("未登录");

  const description = hasBackup
    ? t("已备份真实账号，可随时无损恢复。")
    : t("本地虚拟账号模式；退出后可重新登录官方账号。");

  const nextTarget: SwitchCursorAccountTarget = mode === "virtual" ? "real" : "virtual";
  const actionLabel = switchAccount.isPending
    ? t("正在切换…")
    : mode === "virtual"
      ? (hasBackup ? t("恢复真实账号") : t("退出虚拟账号"))
      : t("切到虚拟账号");

  const confirmTitle = confirmTarget === "virtual"
    ? t("切换为虚拟账号？")
    : (hasBackup ? t("恢复真实账号？") : t("退出虚拟账号？"));

  const handleConfirm = async () => {
    if (!confirmTarget) return;
    const target = confirmTarget;
    try {
      const next = await switchAccount.mutateAsync(target);
      setConfirmTarget(null);
      if (target === "virtual") {
        message(t("已切换为虚拟账号并重启 Cursor"));
      } else if (next.account_mode === "real") {
        message(t("已恢复真实账号并重启 Cursor"));
      } else {
        message(t("已退出虚拟账号并重启 Cursor"));
      }
    } catch (cause) {
      setConfirmTarget(null);
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  return (
    <>
      <div className={className}>
        <div className={copyClassName}>
          <strong>{t("Cursor 账号")}</strong>
          {mode === "virtual" && <small>{description}</small>}
        </div>
        <div className={valueClassName}>
          <span title={modeLabel}>{modeLabel}</span>
          <Button
            size="small"
            disabled={busy}
            onClick={() => setConfirmTarget(nextTarget)}
          >
            {actionLabel}
          </Button>
        </div>
      </div>

      <ConfirmDialog
        open={confirmTarget !== null}
        busy={switchAccount.isPending}
        title={confirmTitle}
        cancelLabel={t("取消")}
        confirmLabel={switchAccount.isPending ? t("正在切换…") : t("确认并重启 Cursor")}
        onCancel={() => setConfirmTarget(null)}
        onConfirm={() => void handleConfirm()}
      >
        {confirmTarget === "virtual" ? (
          <p>{t("将关闭 Cursor，以本用户只读权限备份真实凭据，写入虚拟账号（cursor@ai.com）后重启。可随时恢复。")}</p>
        ) : hasBackup ? (
          <p>{t("将关闭 Cursor，从本地备份恢复真实账号并清理备份，然后重启。")}</p>
        ) : (
          <p>{t("无真实账号备份。将关闭 Cursor 并清除虚拟账号后重启，请在 Cursor 中登录官方账号。")}</p>
        )}
      </ConfirmDialog>
    </>
  );
}
