import { useState, type ReactNode } from "react";
import type { CursorHarnessStatus } from "../../../api/generated";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { Switch } from "../../../ui/Switch";
import styles from "../HarnessPage.module.scss";

export function CursorRestartDialog({ status, title, busy, onCancel, onConfirm, children }: {
  status: CursorHarnessStatus | null;
  title: string;
  busy: boolean;
  onCancel: () => void;
  onConfirm: (useLocalProxy: boolean) => Promise<void>;
  children: ReactNode;
}) {
  const [proxy, setProxy] = useState(false);
  const windows = status?.platform === "windows";
  const supportsProxyLaunch =
    windows || status?.platform === "macos" || status?.platform === "linux";
  const available = Boolean(
    supportsProxyLaunch
    && status?.integration === "enabled"
    && status?.settings_applied
    && status?.ca === "ready"
    && status?.proxy_url,
  );
  const showLaunchModes = windows || available;
  const label = t("通过本地代理启动 Cursor");
  return (
    <ConfirmDialog
      open
      title={title}
      busy={busy}
      cancelLabel={t("稍后手动重启")}
      confirmLabel={busy ? t("正在重启…") : showLaunchModes ? proxy && available ? t("代理启动") : t("普通启动") : t("立即重启")}
      onCancel={() => { if (!busy) onCancel(); }}
      onConfirm={() => { if (!busy) void onConfirm(proxy && available); }}
    >
      {showLaunchModes ? (
        <div className={styles.dialogBody}>
          <p>{t("请先保存工作。将完整退出正在运行的 Cursor，再启动新进程。")}</p>
          {available && (
            <label className={styles.row}>
              <strong>{label}</strong>
              <Switch label={label} checked={proxy} disabled={busy} onChange={setProxy} />
            </label>
          )}
          {available && (
            <p>
              {t("仅本次启动向 Cursor 及本机 Agents Window（Molten）传入代理和 CA，不修改程序文件、全局 shell 配置或系统代理；扩展、终端及 Git 也可能继承该环境。")}
            </p>
          )}
          {windows && available && proxy && (
            <p>{t("若 Agents Window 缓存启用了本地循环，本次将临时关闭它。普通启动或关闭接管时恢复，保留已有的手动设置。")}</p>
          )}
          <p>{t("关闭接管或退出 CR BYOK 后，请普通重启 Cursor 以清除旧代理。端口或证书变化后，请重新选择启动方式。")}</p>
        </div>
      ) : children}
    </ConfirmDialog>
  );
}
