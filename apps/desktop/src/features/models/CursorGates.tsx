import { createContext, useContext, type ReactNode } from "react";
import { useProviderCatalog } from "../../api/providers";
import { useCursorHarness } from "../../api/harness";
import { usePlugins } from "../../api/plugins";
import controls from "../../ui/Controls.module.scss";
import styles from "./CursorSettings.module.scss";

const CaReady = createContext(false);
const ModelsReady = createContext(false);

export function CursorCaProvider({ children }: { children: ReactNode }) {
  const { data: cursorHarness } = useCursorHarness();
  return <CaReady.Provider value={cursorHarness?.ca === "ready"}>{children}</CaReady.Provider>;
}

export function CursorCaGate({ busy, waitingForRefresh, onInitialize, onRefresh, onInstallUserTrust, children }: { busy: boolean; waitingForRefresh: boolean; onInitialize: () => void; onRefresh: () => void; onInstallUserTrust: () => void; children: ReactNode }) {
  const ready = useContext(CaReady);
  const { data: cursorHarness } = useCursorHarness();
  if (ready) return children;
  const installedLocally = cursorHarness?.ca === "untrusted";
  const linux = cursorHarness?.platform === "linux";
  return <div className={styles.gate}>
    <strong>{linux ? t("需要配置当前用户的本地 CA") : installedLocally ? t("需要在系统中信任本地 CA") : t("需要先安装本地 CA")}</strong>
    <span>{linux
      ? t("为当前用户配置 Cursor 的本地 CA，无需管理员权限；更改后需要重启 Cursor。")
      : t("CA 仅保存在本机。点击下方按钮将唤起系统授权窗口自动安装并信任证书（如取消也可改用终端手动安装）。")}</span>
    <button className={controls.primary} disabled={busy} onClick={linux ? onInstallUserTrust : waitingForRefresh ? onRefresh : onInitialize}>
      {busy
        ? t("等待系统授权…")
        : linux
          ? t("配置用户 CA 信任")
          : waitingForRefresh
            ? t("立即检测 CA 状态")
            : installedLocally
              ? t("一键信任本地 CA")
              : t("一键安装并信任 CA")}
    </button>
  </div>;
}

export function CursorModelProvider({ children }: { children: ReactNode }) {
  const { providers } = useProviderCatalog();
  const { data: plugins = [] } = usePlugins();
  const hasConfiguredPlugin = plugins.some((plugin) => plugin.providers.some((provider) => provider.configured));
  return <ModelsReady.Provider value={providers.length > 0 || hasConfiguredPlugin}>{children}</ModelsReady.Provider>;
}

export function CursorModelGate({ busy, onAdd, children }: { busy: boolean; onAdd: () => void; children: ReactNode }) {
  const ready = useContext(ModelsReady);
  if (ready) return children;
  return <div className={styles.gate}>
    <strong>{t("还没有可供 Cursor 使用的供应商")}</strong>
    <span>{t("添加供应商并勾选需要启用的模型后，开启 Cursor 接管即可使用 BYOK 模型。")}</span>
    <div className={styles.gateActions}>
      <button className={controls.primary} disabled={busy} onClick={onAdd}>{t("添加供应商")}</button>
    </div>
  </div>;
}
